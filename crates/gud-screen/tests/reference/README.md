# What xterm.js makes of the same output

The web interface shows terminals with xterm.js. `src/tests/xterm.rs` checks
that this crate gives the same text, colours, cursor, history and wrapped
lines for everything in this folder.

| What | Where from |
|---|---|
| `sessions/*.bin` | Output of real programs in Windows' console, 80x24, recorded by `examples/record.rs`: git, vim, less, cmd.exe, PowerShell |
| `expected/*.json` | xterm.js after each twelfth of a session; after the last with the whole history |
| `streams.json` | Output written by hand in `streams.mjs`, for what the console never passes on, and xterm.js after it |
| `random.json` | The same with 1000 streams put together at random, always the same ones |
| `long.json` | The same with 60 longer ones, full of characters of several bytes |

To make the results again, in this folder:

```
npm ci
node make.mjs
```

To record the sessions again, from the top of the repository, with Git for
Windows installed and an empty folder for the files the programs work with:

```
cargo run -p gud-screen --example record -- <empty folder> crates/gud-screen/tests/reference/sessions
```

They change with the versions of Windows and Git, so look at what changed.

## What differs on purpose

Nothing here depends on these.

| | xterm.js | Here |
|---|---|---|
| Emoji and other characters that Unicode made wide after version 6 | One column | Two, as in Windows' console, so that what follows is in its place |
| Soft hyphen, and about 5,000 characters such as vowel signs of Indic scripts | One column | None; they belong to the character before |
| 86 rare East Asian characters without a meaning yet or of double use | Two columns | One |
| Overline | Drawn | Not kept |
| Half of a paste that ends the brackets, `ESC[201~` | Passed on | Taken out |
| Several lines pasted into a shell that would run them | Sent | `Paste::Ask` |
| Ctrl+C with something selected, Ctrl+V | Sent to the shell | Copy, paste |
| Alt and a symbol | As on an American keyboard | As on the keyboard in use |
| Ctrl+Alt and a letter | Nothing on Windows | ESC and the control character |
| Alt+F4, Alt+Space | Sent to the shell | Left to Windows |
| Mouse reports in the oldest encoding | Lost on the way | Sent |
| Lines above the screen | 1,000 | 10,000 |
| Growing, or narrowing and widening again | Lines can get lost | They stay, see `src/resize.rs`, with the exceptions below |
| When a new size shows | At once | At once while a program fills the other screen. Otherwise when Windows' console draws for it, usually after a few milliseconds, a second at most |
| Combining characters in one cell | Without a limit | 16 |
| Repeating a character (`REP`) | Without a limit | About a screen for each 512 bytes of output |
| A picture that is announced and never finished | Shown after one second | After 150 ms |
| Links to anything but http and https, or of more than 4,096 bytes | Underlined with dashes like others, but not opened | Ordinary text |
| `ESC[48:2:1:2:3m`, a colour without the colour space before it | Taken as 2, 3, 0 | Taken as 1, 2, 3, which is what is meant |
| Restoring the cursor after lines have scrolled | Goes up with them | Stays where it was on the screen, as on real terminals |
| Restoring the cursor within a link | The link comes back with the next change of style | It ends, or is the one from when the cursor was saved |
| A combining character that does not follow a printed one, such as after the cursor moved | Gets a cell of its own | Joins the cell before |
| `ESC[e`, moving down, with lines that scroll | Leaves them | Stops at the last of them |
| Moving up or down with `ESC[?6h` and lines that scroll | Goes too far down by as many lines as are above them | Goes as far as it was told |
| Erasing upwards (`ESC[1J`) from the last column, with lines above the screen | The next line can still count as wrapped, and another one no longer | As if there were none above |
| Tab stops of the other screen | Its own | The same as of the main one |
| Blank left where half of a wide character was deleted | Sometimes without its colours | In its colours |
| A shell after the last one has ended | Keeps the colours, tab stops and modes the last one set | Starts afresh |
| `ESC D` and `ESC E` in a line that was wrapped | Copying still joins the two | It does not |
| Insert mode, and wrapping turned off, next to wide characters | May leave halves behind | Does not |
| `ESC#8` with lines that scroll | Fills some of the screen | All of it |
| Soft reset (`ESC[!p`), questions about settings (`DECRQSS`), `ESC[?6n` | Work | Ignored |
| Character sets other than line drawing | Work | ASCII; programs use UTF-8 |
| One byte control characters U+0080 to U+009F | Work | Ignored |
| Blanks a program wrote at the end of a line | Copied | Left out |

## What can still go wrong with a new size

Windows' console draws its screen again and does not say which lines it moved
into the history by then. `src/resize.rs` finds out from the text. What is
left with lines longer than the screen is wide:

- A line of which only the end was on the screen may stay cut in two there
  when the columns change.
- While a program prints fast, the console sometimes leaves out a character
  where a line is wrapped. It is not in what it sends.
- With many changes of the columns right after each other while a program
  prints, a piece of a long line is now and then missing or there twice.

And what comes from the console itself, with lines of any length:

- When the size changes in the first moments of fast output, before it has
  filled the screen once, some of those lines can be missing. They are not in
  what the console sends.
- The same at any time when the screen gets fewer rows: what was printed in the
  last few milliseconds and does not fit any more is in the console's own
  history, and it never sends it. `src/tests/console.rs` compares with what was
  sent.
- When a program leaves the other screen with the cursor in the first cell, the
  console draws the main one again without saying so. Its lines are then in the
  history as well, even if the size never changed. xterm.js shows the same.
