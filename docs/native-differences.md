# Where the native interface differs on purpose

One line each, compared with the web interface in `app/ui`. Anything else that
differs is a mistake, or one of the [known limits](#known-limits).

## Controls, menus and dialogs

- **Choices** open as a menu of GitGud, inside the window, instead of the browser's list.
- **With the mouse on an item that opens a second menu**, the keyboard stays in the first menu until Right is pressed.
- **Folders in a tree of files** can be reached with Tab and opened and closed with Enter or Space.
- **Fields with several lines** have no corner to drag; they have the size their place gives them.
- **The menu of a field** has GitGud's texts and look, in the language of the settings, instead of the browser's.
- **Tooltips** look like GitGud's menus instead of the system's. A tooltip can cover a message.
- **The smallest texts** (10 pixels) have lines of 13 pixels instead of 14: GPUI rounds each line.
- **When a menu is closed with Escape** the focus goes back to where it was, with its ring. The web page loses the focus then.
- **A press on what has the ring** ends it, also there.
- **Colours change at once** under the mouse, without a fade of 120 ms.
- **Scrollbars** have no arrows, do not change under the mouse and lie above the edge of the text instead of beside it.
- **Boxes to tick** are dark while they are empty, instead of the browser's white.
- **At 125 and 150 percent** a control can be a pixel wider or narrower: GPUI rounds each length, the browser only where something begins. In a row of many this adds up to a few pixels, and the name of a file stands a pixel beside its folder.

## The window

- **A tab whose folder is gone** stays, grey, and can be tried again, instead of being dropped at the start.
- **A tab is shown as soon as it is pressed**, also while its repository is still being opened.
- **Tabs that were not in front yet** show how many files changed at once, not only after the first visit.
- **Ctrl+Shift+Tab on the start page** goes to the last tab.
- **Pressing the profile button or "More actions" again** closes its menu.
- **A stash is found by its commit**, so that the wrong one is not deleted when their numbers change.
- **The status line** keeps to one line in a small window.
- **There is no splash screen**: the first picture has the settings and the tabs.
- **Ctrl+F and Ctrl+Alt+F** do nothing while a menu is open, like every other shortcut. Where AltGr+F writes something, a field gets that.
- **A clone that fails after its dialog was closed** says so.
- **While Focus is shown**, no tab is marked, and the status line shows neither a path nor the last fetch. What runs is shown there also over the settings.
- **Ctrl+Tab in Focus** goes to the repository that was in front.
- **When another program keeps the clipboard**, GitGud says that nothing was copied. The web interface says nothing.

## Settings and profiles

- **Two changes of a profile right after each other**, such as its name and its colour, are both kept. The web interface can lose the first one.
- **When a setting cannot be saved**, what is stored comes back, also after several changes, and never into the profile that was chosen meanwhile. A text stays in its field, with the reason below it.
- **While the settings cannot be read**, the page shows none, and a change from elsewhere says why it is not kept.
- **An editor that is added** has the keyboard in its first field, and each field of the list has a name of its own for screen readers.
- **Whether VS Code was found** is said once that is known, not before.
- **The form of an AI provider** is saved also when another page has opened behind it meanwhile.
- **The form to connect Azure DevOps**, which first looks for the organization, does not open any more when another dialog did meanwhile.
- **Addresses and names that are cut off** on a card can be read in a tooltip.
- **A repository to clone** is not picked any more once a new list is without it.
- **Repositories to clone** are read by screen readers with their owner.
- **Another profile** closes the window of a sign-in and cancels it.
- **"Copy code and open"** opens the page also when another program keeps the clipboard, which it says.
- **The code to type** has no room between its letters: GPUI cannot do that.
- **The filter of the repositories to clone** only gets the keyboard when nobody has gone on to another field.
- **Explanations** are read by screen readers as text of their own, and a card with its name and what is below it.

## What servers and the AI write

- **Signs that change the direction of writing** are shown in descriptions, comments, titles and addresses by their number, such as `<U+202E>`. In titles, names and addresses that goes for signs that nobody sees too, such as U+200B; within a text they are left out.
- **Longer texts than 256 KB**, tables with more than 40 columns and cells with more than 2,000 characters are cut, and it says so.
- **The links of a text** are one stop for Tab at a time, and what is reached scrolls into view. The address shows below the link that has the keyboard, not only under the mouse.
- **Of more than 300 links in view** the others are only text for the mouse. The keyboard gets to all.
- **A long text or discussion** is laid out in several pictures when there is much of it, so that the window answers meanwhile. What is read does not move.
- **What is selected in a text** is copied with line breaks between paragraphs and tabs between the cells of a table.
- **Ctrl+Enter** sends a comment.
- **A comment that was sent** shows before the list is read again, and also when that fails.
- **A text in the settings** is saved also when the settings are closed while it is typed.
- **Pictures of users** are asked for once, and again five minutes after a failure, at most six at once, and kept in the size they are shown in.

## Issues, tickets, news, the reflog and the AI

- **A ticket or card opens below its line**, which stays in view, instead of at the end of the list.
- **The reflog** goes on with the arrows, Home, End and the page keys, has the menu of a commit for each line, and gets the branches that are read later or are new. What happens while it is open is added, and the chosen line stays. Its dates are written as Windows writes them, in the time zone of the computer.
- **The fields for project and text** of a tracker are as wide as the sidebar.
- **An explanation that is closed** ends the request at the provider too.
- **An explanation** is said to a screen reader without its signs, up to 2,000 letters, and scrolls with the arrows, the page keys, Home and End while its Close button has the keyboard.
- **"Auto-resolve with AI"** suggests a text for the conflicts of a file that are still open. The web interface has nothing like it. What is sent is in `site/ai.md`.
- **A message of the AI** never takes the place of what was typed while it was written: then it is offered, and one press uses it.
- **A look for news** ends as soon as the window cannot be seen any more.

## Graph

- **The whole history** is read in the background, up to a million commits, instead of a page each time the end comes near. The search covers all of it.
- **Commits that are being read stay in place** when new ones come above them.
- **A commit that is asked for before it is read** is shown as soon as it is there, instead of a message. The message for a commit that is not in the graph, such as that of a hidden branch, says so, instead of that it is further back.
- **The wheel** moves the history smoothly, unless Windows shows no animations, and it moves either the rows or the lanes, never both.
- **The labels of a commit** stay unfolded on the way from one to the next.
- **In a narrow column** the labels beside "HEAD" have less room around their text, and one that nobody could read any more is counted in the number instead.
- **Times in the history** ("5 minutes ago") are kept up to date while nothing else happens.
- **Tooltips in the history** come only where text is cut.
- **The menu key and Shift+F10** open the menu of the selected commit.
- **When a file above the history closes**, or the commit beside it, the history gets the keyboard if that was in there. On the web page nothing has it then.
- **The search in the history** belongs to its repository, and closing it gives the keyboard back to the list.
- **Pictures of authors** are asked for only when their commits stay in view for a moment, and at most six at once. They get smaller when there are many lanes in a narrow column, but do not disappear.

## Changes and composer

- **Lists of files** are one stop for Tab. Home, End, PageUp and PageDown work in them, Left and Right close and open folders, and the menu key opens the menu at the line.
- **Space on a changed file** goes on to the next one at once, and the keyboard stays in the list.
- **The file whose menu is open** stays marked and keeps its buttons.
- **The description of a commit** grows with its text, from 3 to 10 lines.
- **Spelling** is checked in the languages of Windows that have a dictionary, and in English; a word is right if one of them has it. A text of which most words are wrong, from eight on, is in another language and has no red lines. Names from code and what is in backticks have no red line. A word added to the dictionary is right in all programs.
- **Commit is disabled while there are conflicts**, and its tooltip says why.
- **"Amend last commit"** is disabled when there is no commit.
- **Files in conflict** are lines like all others, above them and in no other list. Everything that solves one is in the menu of its line, where the sides have the names of their branches, and a click opens it. "Mark all resolved" takes all that are ready with one command and says what is left.
- **Files that were in conflict** stay in a list of their own, also those that were solved in another program, and "Undo" puts one back into conflict. What was in it is kept as a copy.
- **What has stopped** is named in the head of the changes instead of in a banner, with its branches. The buttons to end it are below the commit box. A merge, a cherry-pick and a revert are ended by the commit button alone, with the message that is in the box; if more commits are waiting to be picked, it goes on with them.
- **The row for changes in the history** says in amber how many files are in conflict, and opens the first one.
- **A line of a conflict** is disabled while its command runs. Before one side replaces a file that is not the one that was seen, or before that is deleted, it asks.
- **A conflict is solved** in the place of the graph instead of in a field with the whole file: both sides with the names of their branches, a tick for each block and line, and the result below, which can be written in. Half of it can be saved. What is not saved stays when something else is opened, and closing asks. Saving asks first when the file was changed or solved elsewhere meanwhile.
- **Each side of a conflict and the result have a colour of their own**, in the heads, as a bar at the edge and behind the lines. In the result the bar shows whose lines are there, and a sign whether they were taken, written or are still open, so that nothing depends on colours alone. The colours also differ for people who do not see red and green, and code that could not be read on them is a little lighter in this view.
- **When the name of a file leaves no room for its folder**, dots in front of the name say that there is one.
- **The first line of a commit message** keeps showing its end when the focus leaves it, instead of its beginning.

## Code

- **Ctrl+F also searches** hunks and blame, and between the lines of a diff also the removed ones.
- **Find, go to line and the bars of hidden lines** are in the language of the settings and look like GitGud.
- **The search stays open** when another file is chosen, and looks for the same there. "Go to line" closes.
- **With two sides there is one search**, for the side that was pressed last and the new file at first. The match that is selected stays so when the layout changes.
- **The menu of the code** has what works in a file that is only read: copy, copy removed lines, select all, open the web address at the caret, find, go to line.
- **F7 goes to the next change** in place, without Monaco's list of changes.
- **The old file wraps too** when both sides stand next to each other, instead of being cut.
- **Two sides need 600 pixels** instead of 900; in less, the tooltip of the button says why there is one.
- **The old line numbers** stay right when hidden lines above are shown.
- **The head of a hunk stays in view** when long lines are scrolled sideways.
- **Characters without a width** that nobody sees, such as U+200B or U+FEFF within a line, are shown as their code on red instead of in a frame, also in comments, in hunks and in blame. Those that make up a picture (emoji) or are part of a word of another script stay as they are.
- **Letters that look like ASCII, and blanks that are none**, have Monaco's frame also in hunks and blame, and however many there are. Monaco stops at 1,000.
- **Folded lines and the bars of a diff** say how many matches are in them. After a folded line stands how many lines are hidden, where Monaco has three dots.
- **Copying the line of the caret** takes the lines that are folded behind it along.
- **Blocks** go by how far lines are moved in, in every language. `#region` begins none.
- **The names in a bar** go by the look of the line, in every language, and have no pictures. Monaco asks its service for the language, which GitGud only has for a few.
- **The lines that stay at the top** of a file are those of all blocks, also of loops and conditions, as Monaco has them for a language it does not know.
- **A new file of a commit** begins with its first line, without an empty one above it.
- **A mark at the start of a file** (U+FEFF) is shown in hunks only when it was added or removed.
- **Brackets of removed lines** have their colours in a diff with one side too.
- **The path of the open file** is copied with the menu of the right button instead of being selected.
- **After a hunk was staged with the keyboard** the focus goes to the hunk that takes its place.
- **Up and Down on the button of a bar** show 20 more lines, and the line between two sides can be moved with Left and Right.
- **Files with little in common** are compared for a second instead of five; a line above says when the result is less exact.
- **Blame** has colours for files with Windows line ends, and shows more than 5,000 lines, where the web page stops.
- **The strip over the scrollbar** also shows where a diff has changed: removed lines on the left, added ones beside them, what was found on the right, with two sides those of both. On the web page only matches and the caret are in it. What was found is orange as in the text, and the selected match grey. A press on a mark goes to the line, not only near it.
- **Letters that Consolas does not have**, such as Japanese ones, come from the font that Windows chooses for GPUI. It can be narrower than the browser's.
- **A file whose line ends changed**, and nothing else, says so.
- **What Git says about a file with conflicts** is cut after 100,000 bytes, and then says so.

## Terminal

- **Ctrl+C in the terminal** copies when something is selected and interrupts otherwise; Ctrl+V pastes. Both went to the shell. A right click opens a menu with Copy, Paste and Select all instead of the browser's.
- **Pasting several lines** shows them, or the first 5,000 characters, and asks first when the shell would run each at once. Characters that change the direction of writing are shown there by their number, such as `<U+202E>`, and in the address of a link too.
- **The terminal remembers** 10,000 lines instead of 1,000.
- **Ctrl and the key left of the 1** also closes the terminal from inside on keyboards such as the Portuguese, where it was sent to the shell.
- **Alt+F4 and Alt+Space in the terminal** are left to Windows.
- **What is typed while a shell starts** is kept for it.
- **Emoji in the terminal** are two columns wide, as programs expect. They were one, and lines with them out of place.
- **A link in the terminal** asks in GitGud's own dialog, with the whole address.
- **The strip above the terminal** can be moved with Up and Down, faster with Shift; a double click brings back the first height. A window that became smaller limits the panel at once.
- **What else a program sees of the terminal** is in `crates/gud-screen/tests/reference/README.md`.

## Sidebar

- **A branch can be dragged** in the sidebar too, onto another one there, into the graph and from the graph, with the menu that the graph has for it. A commit is marked only when the branch can be dropped there.
- **The lines of the sidebar** are one stop for Tab. Arrows, Page Up and Down, Home and End also reach the headings; Left and Right close and open; Tab goes on to the buttons of the line.
- **While the sidebar is filtered**, a click on a folder does nothing, instead of closing it for later. Hiding a folder means all of it, not only what was found.
- **The filter of the sidebar** stays when another tab was in front. Typing in it scrolls to the top; Down and Escape lead from it to the lines.
- **A hidden branch** has a crossed eye on its button.
- **What is in view in the sidebar** stays where it is when branches come or go above it.
- **The line whose menu is open** stays marked, and has the focus again when the menu is closed.
- **The arrow of a heading in the sidebar** turns at once.

## Pull requests

- **A pull request that is jumped to** scrolls into view, and so does everything in the sections for servers that the keyboard reaches.
- **An open pull request stays open** when the list cannot be read again. What is read in the background and fails leaves what was there.
- **The open pull request keeps its place** when others come above it.
- **A pull request without a title** is called "No title". A screen reader hears its state, its author and when it changed too.
- **After a merge** GitGud fetches quietly, so that the graph has it, also when another fetch was running. Not when looking for new commits is switched off.
- **When the question about a merge is closed**, the keyboard is back on its button.
- **Focus** keeps what it had between two visits and looks again quietly. A repository that cannot be read this time keeps its pull requests, and one whose tab is closed loses them at once. Moving tabs asks nothing again. A repository whose folder is gone is not asked.

## Known limits

What does not work well yet in the native interface:

- **Scrolling up through comments** of very different lengths can jump, and comments that arrive can push the field you type in out of view until the next key.
- **A screen reader** hears only the comments near the view, and cannot open a choice by itself; the keyboard can.
- **Spelling** is not checked in the title of a new pull request. A language added to Windows counts after the next start.
- **Brackets in plain text files** have no frame around them.
- **A selected column** can be drawn beside the mouse where letters are wider than usual, such as Arabic ones.
- **While the interface changes**, the window does not react, for up to ten seconds when the other one hangs. A download of an update starts again afterwards.

And in both:

- **Aborting a merge or rebase** can still lose what another program writes in the moment before Git replaces the files.
- **Copies made before an abort** have no list. Without the message and its entry behind the bell, only the problem log says how to get them back.
- **Continue** adds no "Signed-off-by", even if "Sign off" is ticked. Commit does.
- **`git am` that waits** is not shown as something to continue or abort.
- **Comments on a line of a file on Bitbucket** are shown without the file and the line.
- **Programs that run in WSL** are not noticed when GitGud asks before it closes terminals.
- **A comment at the top of a settings file** edited by hand can move or go when GitGud saves a setting.
