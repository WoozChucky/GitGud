# How GitGud works, and why

Decisions that are not obvious from the code. Please keep this file up to date
when you change one of them.

## Profiles

A profile is a self-contained workspace: name, colour, git identity,
repositories (recent, favourites, open tabs), preferences, AI providers,
hosting servers, Jira, Trello and every stored secret.

**Storage**

- `profiles.toml`: `active` id plus `[[profiles]]` with `id`, `name`, `color`,
  `git_name`, `git_email`. `gone` lists the ids of deleted profiles, which are
  never given again: a command that still waits would run as the new one.
- The `default` profile keeps using `settings.toml` in place, so existing
  installations need no migration and an older build still reads its file.
- Other profiles use `profiles/<id>.toml`, same schema.
- `Settings` remembers which profile it was loaded from; `change()` writes there
  even if the active profile changed meanwhile.
- The CLI reads the active profile through the same `Settings::load()`.
- GitGud, a second GitGud and the CLI change these files. `change()` therefore
  takes a lock (`settings.lock`), reads the file again, applies the change to
  that, and keeps fields it does not know. Programs up to 0.1.4 do none of this
  and drop unknown fields, so new fields are better kept in another file.
- An interface sends the preferences as it had them and as they are now. Only what
  differs is written, so two windows, or a person with an editor, do not undo each
  other. Comments and the order of the file stay (`toml_edit`), except inside a
  list whose entries changed, such as the AI providers.
- A file that cannot be understood is copied to `.broken` before anything takes
  its place. The event `gud://settings-damaged` has the interface say so.

**Secrets** stay in the OS credential store. Credential functions take the
profile id. `default` keeps today's entry names (`int:github`); others are
prefixed (`<id>/int:github`). No fallback between profiles: a work token must
never be used from the personal profile. Remembered git credentials follow the
same rule. With `GUD_CONFIG_DIR` set, `test-<start of the folder's SHA-256>/`
comes before the name, so a test copy never sees or changes a saved login.

A secret and what it is for, such as the server of a token or the address of an AI
provider, change together (`Settings::change_login`): the old secret goes first,
then the settings are saved, then the new secret comes. When a step fails, all is
put back. So an old token never stands beside a new server, not even after a crash
between two steps; the worst is that one connects again. Windows does not tell
capital letters apart in names of secrets, so two AI providers whose names differ
only in those are refused.

Another GitGud and the `gud` command change the same file and the same secrets. So
all of such a change is one step for them (`Settings::turn`, a lock in the settings
folder), and a secret is only given out while the file still names the server this
program knows (`Settings::secret`). Otherwise nothing is sent or stored, the
accounts are read again, the event `gud://accounts-changed` has both interfaces show
them, and the user can try again. A secret has no note about its server, so those
from earlier versions go on working. The secret of a server of one's own is none
for github.com or gitlab.com.

**Git identity**: when set, it is passed to git as command-level `user.name` /
`user.email` config. Empty means git's own configuration applies.

**New profile** copies preferences from the current one, but no repositories,
integrations or secrets. Deleting a profile removes its file, its secrets and
its notices; the default profile and the active profile cannot be deleted.

**Races**: another profile can be chosen at any moment, also while a command
waits for Git, a server or its turn, and the core has it a little before the
interface shows it. So the core has no way to "the accounts of the active
profile":

- A command that uses an account is told whose it is: a `ProfileId`, or the
  `Host` or `TrackerAccount` that came with what the interface shows. These name
  the profile, the server, the repository and which login it was, and hold no
  secret.
- `Core::account` compares that with what is in use before the command waits for
  anything, and takes a copy of settings and vault that the command then keeps.
  With another profile, account or server nothing is done: the error is
  `OTHER_PROFILE` or `OTHER_ACCOUNT`, which both interfaces put in words, and
  what was typed stays.
- `clippy.toml` of `gud-app` forbids every other way to tokens and keys, so a new
  command cannot forget it.
- What has begun ends with the account it began with, also in Git: name, mail and
  logins are fixed when the command is given, not when its turn comes.
- Commands of Git and those for the lists of repositories have no account in their
  arguments. A `Core` for one command knows in which profile it was given instead:
  `Core::run` and `run_ordered` make one, and `Core::of` does for the web page,
  which adds the profile that it shows to each of them (`OF_THE_ACTIVE_PROFILE`).
  Git works for that profile then, whichever is the active one, and a list of
  another profile is not changed.
  A checkout or a reset is one of them too, because Git LFS may have to download
  the files with a login. The rest is listed in `contract.test.ts`, so that a new
  command cannot be forgotten.
- None of them begins while another profile comes. Operations wait until it is known how that ends (`Flow::run_steps`,
  `Workspace.operate`): when it fails they go on, otherwise they are dropped and
  that is told. A clone, a background fetch, a favourite and opening a repository
  are refused at once (`app/while_here.rs`, the wrapper of `invoke` in `app.ts`).
  In the native interface `clippy.toml` forbids every other way.

## Repositories

No scan roots in the UI. Three ways in, all from one dialog (top bar `+`, home
page, Ctrl+O):

- **Find**: search over favourites, recent and repositories found on disk. The
  lookup covers existing `repo_roots` plus the folders next to known
  repositories, so it needs no configuration. It runs again each time the
  finder opens. A typed path is offered as "open this folder", after matches.
- **Open**: folder picker. Any folder inside a repository opens its root. A
  folder that is not a repository gives an error and changes nothing.
- **Clone**: URL, or pick from the repositories of a connected GitHub or GitLab
  account; destination folder is remembered per profile. Progress is shown and
  the clone can be cancelled, which removes the partial folder.

Open tabs and the active tab are stored per profile and restored at start.
Restoring does not reorder the recent list.

## Two programs on one core

GitGud has two interfaces, each a program of its own. Web is the default; native is
a preview.

- `gitgud.exe` (`app/src-tauri` and `app/ui`) shows the web interface with WebView2.
- `gitgud-native.exe` (`app/native`) draws the same with GPUI, without a browser.
- What GitGud does is in `gud-app` and the crates below it, for both: Git, accounts,
  settings, updates, terminals, the one instance. It knows no window and no Tauri;
  CI checks that. What happens there reaches an interface as an event.
- What an interface decides without drawing it, such as what a menu offers or when
  a commit is ready, is in `gud-ui-core` for native and in `app/ui/app` for web.
  Rules that are easy to get wrong have their cases in a file that the tests of
  both read, such as `tab-cases.json`.
- Both use the same settings, profiles, secrets, tabs and unfinished messages, so
  nothing is converted when the user changes from one to the other. Only what the
  page of older versions kept by itself is handed over, once (`imported`, see below).
- Code that only one of them needs stays out of the other: they are built one after
  the other, because Cargo would otherwise give each what the other asks of the
  crates they share.
- What native does is in [native-parity.md](native-parity.md), with the test that
  shows it, and what it does differently on purpose in
  [native-differences.md](native-differences.md). Anything else that differs is a
  mistake.

## Starting

- One GitGud per Windows session. A further start sends its arguments to the
  one that runs, which comes to the front, and ends
  (`crates/gud-app/src/lifecycle/instance.rs`). Names and message are those of
  Tauri's plugin, which versions up to 0.1.4 use, so both understand each other.
- With `GUD_CONFIG_DIR` set the names end with a part that stands for the
  folder: a test copy runs beside the installed one and gets none of its links.
- What a start, a `gitgud://` link or the `gud` command asks to open waits in
  the core until the page takes it (`take_pending_open`); after that it comes as
  the event `cli://open-repo`. A page that loads again is waited for too. A folder
  that has not answered after ten seconds no longer holds up the next one.
- A GitGud that runs as administrator takes nothing from other programs, on
  purpose: git would run what a repository's configuration names with an
  administrator's rights. A second start says so. When the running one does not
  answer within ten seconds, the second offers to close it.
- `gitgud://` links are registered at every start. A copy built from source
  leaves them to another GitGud that is there.
- `gitgud.exe` decides which interface opens
  (`crates/gud-app/src/lifecycle/interface.rs`), before it reads any profile, and
  prints the reason to stderr. Anything missing, damaged or unknown means web,
  because web can always update GitGud. Shortcuts, links, `gud` and the installer
  start `gitgud.exe`, whatever was chosen. `gitgud-native.exe` started by a user
  starts it too; with `--interface native` it goes on alone, for developers.
- `interface.json` holds what the user chose (`{"interface": "web"}` or
  `"native"`) and is only written for a choice. `--interface web|native`, or
  `GUD_INTERFACE`, decide for one start and are not passed on.
- Native is not tried while the page has not handed over what it remembers
  (`imported` in `ui-state.json`), after two starts in a row that failed, or
  after three bad endings within a day (`native-run.json`). Another version,
  another graphics driver or a new choice ends that pause.
- The native program counts only when `gitgud-native.exe` is beside
  `gitgud.exe`, as long as its own headers say, and of the same version
  (`program.rs`). One that an installer or a virus scanner left halfway counts as
  not installed.
- While native runs it holds `native-alive.json`, and a normal end empties it
  (`alive.rs`). The next start of either interface counts a file that still says
  something as a crash, and notes it in the problem log. When the user has signed
  out of Windows since, or the computer was off, it is no crash; the time of the
  sign-in tells, because Windows only sleeps when it is shut down. It is the same
  for programs that run as administrator.
- A native program that starts before the last one is gone waits half a second
  for that file, and goes on without it then. It takes the file, and counts what
  it says, as soon as the other one lets go. The file is never removed, because
  whoever waits for it would then hold one that nobody finds.
- One program hands over to the other (`handover.rs`): `gitgud.exe` to the native
  one at a start, and either to the other when the user changes the interface.
  The old one starts the new one, which finds a number for it in
  `GITGUD_HANDOVER`, and gives nothing up before the new one is *able*: native has
  drawn two pictures in a window that nobody notices, web has found WebView2.
  Then the old one saves everything and stops writing (*released*). The new one
  reads, shows itself and says that it is *ready*; only then does the old one
  write the choice, pass on what others asked to open, and end.
- When that fails (10 seconds until *able*, 30 until *ready*), the new program is
  ended and the old one goes on, only without its terminals once it had let go.
  At a start web opens instead. The choice stays, and `native-run.json` has the
  reason. When the old one is gone, the new one takes over.
- Both hold the mutex of the single instance during the change, so no third
  start gets in between. One that finds no window waits.
- The interface does not change while Git works, a clone or a sign-in runs, Git
  waits for an answer, or something is on its way to a hosting service or a
  tracker (`Core::busy`). The same goes for updates.
- When the graphics card is lost while native is used, GitGud opens again by
  itself, once until it has worked for a minute. After any other crash nothing
  starts by itself.
- `tools/test-switch.ps1` tries all of this with the real programs.
- Web offers the native interface (`interface_state`) as long as nothing was
  chosen, native is installed and has not failed in this version, and the offer
  was not answered (`gg.native-offer` in `ui-state.json`). A native window that
  came up once is an answer too. The card waits for the first look for updates,
  at most ten seconds, and stays away while there is an update. The entry in the
  bell shows it again, also after "No thanks".
- What cannot be saved at the end, because the disk does not answer or refuses,
  keeps nobody in GitGud, unless it is a text somebody typed. `gg.unsaved` in
  `ui-state.json` says so, and the next start tells it.
- Work on a conflict that is in no file yet is only in the memory of the
  interface. It asks before a change or an update; native also before it closes.

## Layout

The same in both interfaces.

- **Top bar**: profile switcher, repository tabs (drag to reorder, count of
  changed files), `+`, then Focus view and settings. On the web page dragging uses
  pointer events: Tauri takes over WebView2's handler for dropped files, and with it
  HTML drag and drop, which begins on Windows but never arrives anywhere. Where a tab
  lands is decided by `landing` in `workspace.ts` and `gud-ui-core`, which share
  the cases in `tab-cases.json`.
- **Left panel**: only the open repository. One filter covers all sections.
  Branches fold at `/`. Click selects the commit, double click checks out,
  right click or the hover button opens the menu. Creation is a `+` in the
  section header. Remotes are added, edited and removed here.
- **Centre**: toolbar, then the graph, a commit's file or a changed file; in the
  native interface also a file whose conflicts are being solved.
- **Right**: changes with the composer, or the selected commit. While files are in
  conflict, or were in the step that waits, the native interface has all changes in
  one list: those files, the solved ones, all others.
- The window reopens with the size, position and maximized state it was left in
  (`window.json` in the config folder, shared by all profiles).
- Pane widths are remembered but shrink in a small window (minimum 900 px), so
  the toolbar always fits.
- With `GUD_CONFIG_DIR` set, WebView2 keeps its data in `webview2` in that
  folder, so a test copy neither sees nor changes the usual layout.

## What the interface remembers by itself

Pane sizes, folds, hidden branches, notices and unfinished texts are in
`ui-state.json` in the config folder, shared by all profiles and by every
interface: `version`, `imported`, and `values` by key. A key ends with the path
of a repository or the id of a profile where it is about one.

- Values follow a moment after a change, many at once, and at the end. While the
  file cannot be written, GitGud tries again and again. An update is refused as
  long as a text somebody typed is not in the file; a pane size does not stop it.
- The web interface handed over its `localStorage` once (`imported`). It still
  writes the layout there as well, so that going back to 0.1.4 loses none of it.
- Unfinished commit messages (`gg.draft.<path>`) and pull requests
  (`gg.pull-draft.<path>.<branch>`) are private: they are only in this file,
  never in `localStorage`, a log or a problem report.
- A commit draft with "Amend" ticked names the commit it is for (`head`). Once
  another one is checked out or on top, the tick goes, and so does the message
  that was loaded with it unless somebody changed it.
- A file that makes no sense is kept as `ui-state.json.bad`, and GitGud starts
  with defaults. One with a higher `version` is kept as `ui-state.json.v<n>`.
  That number only goes up when older versions would misread the values: new keys
  are no reason, because everybody keeps those they do not know.

## Decisions worth knowing

- A failed git command shows its full output in a panel, not only a toast.
- Git prompts are answered from the profile that started the command: command
  ids are `<profile>/<uuid>`, and `Unknown/<uuid>` while no list of profiles can
  be read. For any id but a profile's, the user is asked. `remembered` in the
  settings lists credentials the user asked to keep, so deleting a profile can
  delete them too. A credential is stored when its git command ends with code 0
  without git reporting that a sign-in with it failed, and deleted when git does
  report that. Within a command an answer is used again, unless the same program
  asks again, as `ssh` does after a wrong passphrase: then it was refused.
- A prompt nobody waits for any more (its time ran out, git ended, or the helper
  hung up) is closed by `gud://prompt-gone` with a notice.
- Of the Git folder the file watcher counts what says something that is shown:
  HEAD, index, refs, config, stashes, `shallow`, the files about ignored and
  left out paths, marks of a merge, rebase, revert or cherry-pick, and the place and
  HEAD of other worktrees (`is_state` in `gud-watch`). So commits made in a
  terminal appear. That only works because every git command sets
  `GIT_OPTIONAL_LOCKS=0`; otherwise each refresh would trigger the next.
- A linked worktree and a submodule are watched in their folder and also where Git
  keeps their data. While a tab shows one, Windows does not let the folder with
  that `.git` be renamed ("Access is denied"), which would break the worktree too.
- A refresh comes half a second after the last change. While changes do not end,
  as during a build, it comes after 2 s, then 4, 8 and 16 s.
- Staging, unstaging and discarding reread status and conflicts only
  (`changes: 'files'`), and so does a change of files or of what is staged that
  the watcher tells of (`heard` in `gud-watch`); everything else rereads
  the whole repository. In doubt it is everything else: names that begin with
  `.git`, folders that come or go where there are worktrees or submodules, and
  events that do not say what has changed.
- Three things are shown that no watched file tells of: settings that Git includes
  from a file with another name, the folder of another worktree that was deleted by
  hand, and a tag made in a submodule. They are read when the window gets the focus,
  and with the next change of files when everything was last read five minutes ago
  (`FULL_AGAIN`). The same when something could not be read then, but only once:
  what fails twice may never be there, and is left to the five minutes, the focus
  and changes of more than files.
- The watcher also tells when the last change was. A refresh that began after it
  and could read everything has seen it, so nothing is read again (`Refresh` in
  `gud-ui-core`, `refresh` in `workspace.ts`). That is how a command of GitGud is
  followed by one refresh and not by two. So whatever fails, or is dropped because
  something else came first, has to say that it did not read everything. Older
  commits are asked for once: a refresh that ends meanwhile brings them itself.
- On Windows every start of a program costs time, and the `git` in the `PATH` is
  a wrapper: a question costs three processes, the wrapper, a console and Git.
  `GitExecutor::plain` starts Git itself and without a console, but Git then
  misses what the wrapper sets up (`PATH`, `HOME`), so it is only for questions
  that start nothing else. Only the wrapper of Git for Windows is passed by, known
  by the folders beside it; another one may set up something of its own. `status` can run filters, a fetch needs helpers, and
  whatever changes something runs hooks: those keep the wrapper.
- What a refresh reads is asked together (`repo_files`, `repo_overview`,
  `repo_lists`), so that nothing is asked twice. They do not keep answers for the
  next time: which files an answer comes from is Git's business. Remote branches,
  tags and stashes are one question; when that fails, because of one broken ref,
  each is asked for by itself.
- To solve a conflict in GitGud, only Git divides the file. `ops::to_merge` starts
  from the file in the folder with Git's markers, so what was solved before is
  text. It counts as readable only when no version has such lines itself.
  Otherwise, and to start again, `git merge-file` divides the three versions, with
  longer markers if needed. `gud-merge` reads that and changes no byte outside of
  what is chosen. What is no text on both sides (binary, another encoding, LFS,
  links, submodules, deleted, over 5 MB) is refused with a reason, and only whole
  sides and the merge tool are left.
- Only the native interface solves conflicts line by line (`app/native/src/merge`):
  both sides above, the result below, and `gud_merge::Merge` between them, which
  also undoes, so ticks and typed words are taken back in their order. The web
  interface has a field with the whole file and Git's markers.
- What was decided and typed there and is not saved is in no file, not even in
  `ui-state.json`. It outlives the view, the tab and a change of the profile, and
  GitGud asks before it ends. Saving with conflicts still open writes them with
  Git's markers, so it can go on later, also in another program.
- The AI is asked about open conflicts in JSON and answers with one JSON object for
  each (`gud-ai`, `conflicts.rs`), so a file cannot change the form, and whatever
  does not fit it leaves its conflict open. `ai_solve_conflicts` adds the common
  ancestor, which Git's markers seldom have, and answers only while the file is in
  the conflict that was asked about. The editor puts the texts only where nothing
  is decided by then.
- Which files were in conflict in the step that waits is known to Git alone
  (`ls-files --resolve-undo`), so files solved in a terminal are known too
  (`ops::solved`). Git keeps that also after the commit, so only what the index has
  and HEAD has not counts. Putting a file back into conflict writes the versions
  back into the index, and the file with Git's markers if both sides have one; what
  was in it goes into a copy first, as below. Files are marked as solved all in one
  `git add`: not those with markers, those of which one side is missing, submodules,
  and those that are still exactly ours, as nobody may have looked at them.
- Ending a merge, revert or cherry-pick with `--abort` or `--skip` is a `git reset
  --merge`: Git throws away everything that is staged without a word, also
  changes from before and new files that were staged since. After a rebase it is
  a `git reset --hard`, and all changes of tracked files go. Ignored files where
  Git writes one, commits made meanwhile and picks that are done go too.
  `ops::ending` compares contents: what is not proven to come from a commit or
  from Git's own merge is named (`repo_stopped_loses`), solutions of conflicts
  included. So is what a filter takes out of a file, such as the outputs of a
  notebook, as Git calls that file unchanged and replaces it. After a skip, what
  the commits that are still to come would replace counts too. Nothing is done
  without consent for exactly those contents. Own files are taken out of the index
  first where that saves them. What `--autostash` put away comes back or stays in
  the list of stashes.
- An ending goes on only when everything it takes away is in a copy, or was named
  as something that is in none and agreed to. When there is work that is in no
  commit, GitGud copies it first (`ops::kept`): a tree below `refs/gitgud/kept/`,
  which no log, branch list or stash list shows, and which `git gc` keeps. Right
  before Git runs, everything is looked at again; if somebody has gone on working
  meanwhile, it begins anew, with a new question if other things would be lost.
  Only the last tenths of a second before Git replaces the files stay open. Files
  over 16 MB, what is beyond 64 MB together, and repositories inside a folder that
  goes are in no copy.
- **Files that Git ignores can be in such a copy**, for example one with passwords,
  when Git would replace them. The question has to say in a plain sentence that
  they stay in the repository for 30 days. A clone, a fetch or a push does not take
  a copy along, but `clone --mirror`, `push --mirror` and `bundle --all` do. Files
  that the ending leaves alone are not copied.
- A copy goes after 30 days, and not before 14 days after GitGud has found it to be
  that old: a wrong clock must not take a young one away. Refs that do not look
  exactly like those of GitGud are never touched. `repo_kept` lists the copies,
  `repo_kept_delete` removes one, and `repo_kept_bring_back` writes one into a
  new folder, all of it or nothing. The message after the ending and the entry
  behind the bell have a button for that. The problem log has the commands for
  it without GitGud.
- Settings, integrations included, belong to the profile, never to a repository.
  No tab is highlighted while they are open; choosing one leaves settings.
- "Write with AI" describes what the commit button would commit: the staged
  changes, every change when nothing is staged, or the whole commit when
  amending. New files that were never staged are sent by name only, because
  they may hold secrets. Typed text goes along as notes and Undo brings it
  back. Drafts live in `app/ui/app/drafts.ts`, outside the panel, so an answer
  that arrives after switching tabs is not lost.
- A submodule opens as a tab of its own, kept next to the repository it was
  opened from (`RepoTab.parent`). The back button closes it. It also closes with
  its repository, is not added to the recent list, and is left out of "Pull all".
- The graph gives every line a lane of its own (`crates/gud-graph`), and
  `fitLanes` narrows the lanes when there are many.
- The web interface asks for the graph in pages, as one list. The native one
  reads the whole history from one `git log` (`ops::graph::stream`) into a
  `GraphModel`, which grows without changing what is already shown. Lanes are
  the same in both; a test compares them. `gud_graph::paint` turns the visible
  rows into lines and dots, so the drawing can be tested without a window.
- A panel that throws shows the error in place (`app/ui/shared/Guard.tsx`)
  instead of blanking the window.
- AI answers are shown as Markdown by `app/ui/shared/Markdown.tsx`, which builds
  elements from parsed tokens: pictures are never loaded, only linked, and HTML
  beyond plain layout tags stays text. Issues and comments use it too.
- `app/ui/app/sync.ts` fetches the open repository in the background and bumps
  `poll`. Panels that show a host's data reload on `poll` without a loading
  state, and keep what they show when that fails (`shared/repoItems.tsx`).
- Working changes keep their own hunk view, for staging by hunk; Monaco only
  colours it (`features/diff/highlight.ts`).
- Pull requests are created in GitGud (`features/pull-requests/CreatePull.tsx`,
  `crates/gud-app/src/pulls.rs`). Hosts that are not connected get their website
  instead. A branch that follows another one, such as `origin/main`, is published
  under its own name first.
- Going to a remote branch checks out the local one and fast-forwards it.
- Open sections and folders of the left panel are remembered per repository.
- Issues belong to the host of `origin`. Azure DevOps has work items per project;
  Bitbucket has no issue tracker any more, so the section is hidden.
- Author pictures come from gravatar.com, only while that setting is on.
- `hidden` in a `MenuItem` removes it; `disabled` shows it greyed out. Hide what
  can never apply, disable what does not apply right now.
- Tests have servers of their own. With the feature `test-hosts`, which only
  tests turn on, the addresses of Bitbucket, Codeberg, Azure DevOps, Trello and
  the sign-ins can be set (`crates/gud-app/src/addresses.rs`), and every request
  to an address other than 127.0.0.1 fails before its name is looked up
  (`gud-http`). `ci.yml` refuses a program that has it.
- `gud-http` makes every client that `gud-integrations` and `gud-ai` ask with. A
  request with a secret follows a redirect only to the same scheme, host and
  port. What a server says goes through `without` before it is cut and shown, so
  that no part of a secret is in an error.

## Architecture of the web interface

That of the native one is in [its README](../app/native/README.md).

- `index.html` holds one root element and the splash screen.
- `app/ui/app/` owns the shell: state, commands, layout. `fake-backend.ts` and
  `shell.test.tsx` test the whole application without Tauri.
- `app/ui/features/*` stay presentational or self-contained.
- Everything per-repository is keyed by path, so a late response can never land
  in another repository. Answers for a previous profile are dropped.

## Updates

- Both interfaces update GitGud through the same commands of the core
  (`crates/gud-app/src/updating.rs`), which also decides when GitGud may end.
- One installer has both programs, always of the same version, and closes both
  before it replaces them. It opens `gitgud.exe`, which opens the interface that
  was chosen.
- `gud-update` reads `latest.json` of the newest published release. An update is
  only run when its signature matches the key in `tauri.conf.json`, and when it
  was signed for the version announced, so an old installer cannot be offered as
  a new one. Nothing is fetched without https.
- `build.rs` of `gud-update` takes the key and the address of the feed from
  `tauri.conf.json`, because `tauri build` signs with what is there. The section
  `plugins.updater` stays, although no plugin reads it any more.
- The download runs in the background, and is given up when nothing arrives for
  30 seconds. Installing closes the app, so it is asked first and refused while
  git is working or somebody is signing in.
- Everything is saved before the installer starts, as it may end GitGud at any
  moment; a text that cannot be saved stops the update. The installer is started
  first and GitGud ends after that. When a policy or a virus scanner does not let
  it start, GitGud goes on and says why.
- As soon as the installer runs, further starts wait for the end of this GitGud
  instead of handing over a folder nobody would see any more.
- What can go wrong has a text in every language, under `updateError`. Only the
  technical reason at its end is shown as it came, in English or in the language
  of Windows.
- To try an update, build with the feature `test-feed`. It accepts another key
  and a feed at `http://127.0.0.1`, given to `tauri build` with `--config`, or in
  the variable `TAURI_CONFIG` when Cargo builds a program alone. CI and the
  release workflow check that no dependency turns it on by itself. They do not
  look at the finished program, so nothing may be built for a release with
  `--features`.
- A copy without `uninstall.exe` next to it was built from source. It opens the
  release page instead.
- The installer never asks about the bundled Git during an update: it refreshes
  the copy that is there, or leaves it out.
