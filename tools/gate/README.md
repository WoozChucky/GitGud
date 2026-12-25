# The gate: web and native compared

Measures both interfaces from outside, with the same yardstick, to decide whether
GitGud goes on with the native one.

    pwsh tools/gate/run.ps1

Before that, build what ships, each by itself:

    npm ci; npm run build:frontend
    cargo build --release -p gud-askpass -p gud-seqeditor -p gud-editor -p gud-unzip
    npx tauri build --no-bundle
    cargo build --release -p gitgud-native

The first run clones two public repositories into `-World` (0.6 GB, a few
minutes); nothing else reaches the network. Five runs take about an hour and a
quarter, `-Runs 3` about 40 minutes: half of that is waiting until a program is
idle. `-Parts` runs only some, `-Check` tests the yardstick itself. `-IdleSeconds` has to stay a
multiple of 60, because GitGud looks for new commits once a minute.

Results are in a folder of their own: `summary.md`, `raw.jsonl` with every
number, `about.json` with the computer and the hashes of both programs, and
`pictures` of each state, to see that both showed the same.

**While it runs** nobody may use the computer: windows come to the front, and a
key or a mouse that moves is noted as a disturbance. It has to be on mains, not
locked, with the mouse pointer near the edge of the screen. Escape, held for a
second, or Ctrl+C in the console ends it. All programs are in a job of Windows
that ends with the tool, however that ends, and `gitgud://` links are given back
to who opened them.

## What is measured how

Every run is a new start. Web and native take turns, and in who is first.
Settings are the same at each start, without the pictures of authors, which come
from gravatar.com; the folder of WebView2 stays, so that starts
are warm. The window has 1600 by 1000 pixels inside of its frame.
Mouse and keyboard are messages to the program's own window, those of the user are
never used.

| Part | What |
|---|---|
| `start` | From just before `CreateProcess` until the history looks as it does in the end (99 % of its lines of pixels). One start before does not count. A cold start is not measured: that needs a restart of Windows |
| `big` | rust-lang/rust, more than 350,000 commits: start, memory after 30 s, scrolling, clicks on 12 commits, the changes of a file with 50,000 lines, 40 keys each in terminal and commit box, a terminal that prints without end |
| `typing` | 2,000 letters, one every 2 ms, into commit box and terminal, while a branch comes and goes and the history is read each time. Compared with the draft GitGud has saved, and with what the shell has received |
| `use` | Three repositories, memory after 30 s; then 50 files opened and closed and much scrolling, and memory again 15 s later |
| `idle` | Small repository: memory after 30 s, then processor time in front, behind the other program and minimised, with the Git it starts and without. Both are open for that, each with its own copy of the repository |
| `pages` | Once, whatever `-Runs` says: memory in a small repository, then every page is opened and closed again, and memory 30 s later. `pictures` shows each page. With the host, the Jira and the AI of `tools/native-shots`, all on this computer |
| `work` | Only native, in a build with the frame marks of GPUI (`marks`): processor time to draw a frame and hand it over |

**Frames** come from Desktop Duplication: every picture Windows has composed, with
the time it was shown. The tool compares the part that has to move with the
picture before. The wheel turns every 4 ms, so each refresh of the screen should
show something new, and the time between two *different* pictures is what a user
sees, whatever a program is drawn with. The events of DXGI (as PresentMon reads
them) need administrator rights, and `DwmGetCompositionTimingInfo` no longer tells
about single windows. Marks inside of the programs tell different things
in each.

The wheel has to move both programs equally far, or one has more to draw. The
summary says so when it does not. (A wheel message for the innermost window of
WebView2 arrives twice, so it goes to the window around it.)

`run.ps1 -Check` first makes up a key and a move of the mouse, by one pixel and
back, and fails when they count as somebody's. Then it shows the yardstick a window
that leaves out pictures on purpose and answers keys 0, 50 and 100 ms late, and
fails when it finds anything else. Run it first: on a busy computer it can fail by
one refresh in one gap, or say that the tool does not keep up. Runs in which the
tool fell behind are marked by the same limit.

**Memory and processor time** are those of all processes of the job: the program,
WebView2, console hosts, Git. What runs in the terminal is listed but not counted
as memory. Private bytes are what a program has asked for, the private working set
what of it is in memory now.

Idle, what runs all the time is counted in cycles of the processor. Windows' own
processor time looks 64 times a second who is running: a program that wakes for some
microseconds in step with the screen is met far too often or never. The Git that
comes and goes once a minute is too short-lived for the cycles and stays in ticks.

**Disturbances.** Before and during each run the tool notes what other programs
do. Above 5 % of the computer on average, or 15 % in one second, or when somebody
uses the mouse or the keyboard, or something lies above the window, the run is
marked. Marked runs are left out as long as three others are there.

Input that a program has made up does not count: Windows marks it, and the tool
looks at that mark and the time of an event, never at which key it was. GPUI
presses Alt when a window is activated, for which every native run once counted as
disturbed. Input that Windows notes and the tool cannot see counts as somebody's.

## What to keep in mind

- The wheel is small steps, as from a touchpad. With animations of Windows off, as
  here, whole notches would let both programs jump. A notch is 100 pixels of the
  history and 50 of a file in both.
- `Fast and far` goes past the 500 commits web reads at first. There it stands
  still until Git has read more, which is waiting and not drawing.
- The long file is TypeScript, which Web's editor checked for errors nobody could do
  anything about. It does not any more: half a minute after opening, web took 919 to
  926 MB with the check, and 670, 673 and 918 MB without. It varies, so look at each run.
- Pictures Windows has merged for the tool count as shown, for both programs.
- The work for a frame has no share of the graphics processor. If that is late it
  shows in the time between pictures.
- Desktop Duplication itself costs a little, the same for both.
- Authors have no pictures and nothing can be fetched from the network. The small
  repository is fetched from a folder once a minute, as by default.
- `try` starts one program and takes pictures, to find the places of clicks again
  when the layout changes: `gate try WORLD target/release OUT web big rust
  wait:9000 shot:a`. It can also say what each thread of the program does
  (`threads:30`), where the main thread is when it does not wait (`samples:30`),
  what typing costs Windows Defender with and without a branch that comes and goes
  (`letters:2000,2,1`), how many processes the program has started
  (`do:git branch topic wait:5000 count:branch`; `do:` runs something in the last
  repository), and with `GATE_MARKS` set to a file, where the time from a
  key to its picture goes in native (`keys:...`).
