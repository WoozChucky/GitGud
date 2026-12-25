# Is the native interface faster?

GitGud has two interfaces: the web one in `app/ui`, shown by WebView2, and the native
one in `app/native`, drawn with GPUI. Before more was built, both were measured to
see whether the native one is worth going on with. This is what came out on
25 December 2026. Not everything of the web interface was in the native one then, so
it will be measured again.

**In short:** the native interface kept all twelve budgets that were set before. It
starts sooner, needs less memory and leaves out no pictures while scrolling. It uses
more of the processor while nothing happens, shows a key in the commit box a little
later, and its slowest clicks were slower.

## How

The tool is in `tools/gate`; its README says how each number is taken, and anybody
can run it. What matters most:

- It looks from outside, in the same way at both: at the pictures Windows shows and
  at the memory and processor time of all processes of a program. For the web
  interface these include those of WebView2. Nothing a program says about itself is
  compared.
- Both were release builds of the same commit, with the same settings, the same
  repositories and a window of 1600 by 1000 pixels.
- Five runs each, taking turns. Every run is a new start. A number below is the
  median of the five, with the smallest and the largest in brackets.
- The wheel, clicks and keys were messages to the window. It was checked that the
  same wheel moved both equally far, and that both had opened every file.
- The repositories: a small one, and rust-lang/rust with 352,937 commits. The long
  file has 50,000 changed lines.

The computer: Intel Core i7-13850HX, 64 GB of memory, the graphics of the processor
(Intel UHD Graphics), one screen with 1920 by 1200 pixels at 60 Hz and 125 percent,
Windows 11 with its animations off, on mains.

## Budgets

They were set for the native interface before it was measured.

| What | Budget | Native |
|---|---|---|
| Between two pictures while scrolling, 99 %: history | at most 18.67 ms | 17.7 ms |
| The same, long file | at most 18.67 ms | 17.8 ms |
| The same, a terminal that prints without end | at most 18.67 ms | 16.9 ms |
| Work for a picture, 99 %: history | at most 8 ms | 3.13 ms |
| The same, long file | at most 8 ms | 3.13 ms |
| The same, terminal | at most 8 ms | 2.33 ms |
| Commits on the screen after a warm start, small repository | at most 400 ms | 244 ms |
| Private memory, small repository, idle | under half of web, 93.4 MB | 75.0 MB |
| Of that in memory at the time (private working set) | under half of web, 63.0 MB | 46.9 MB |
| Processor while idle, in front | at most 1 % of a core | 0.82 % |
| The same, behind another window | at most 1 % of a core | 0.76 % |
| The same, minimised | at most 1 % of a core | 0.82 % |

The work for a picture comes from marks inside of the native program and has no
counterpart in the web interface.

## Where native is better

| What | Web | Native |
|---|---|---|
| Start until commits are on the screen, small repository | 555 ms (543 to 566) | 244 ms (239 to 246) |
| The same, 352,937 commits | 2720 ms (2687 to 2736) | 2305 ms (2303 to 2321) |
| Private memory, small repository, idle | 187 MB (177 to 190) | 75.0 MB (74.7 to 75.8) |
| The same, 352,937 commits | 191 MB (181 to 193) | 122 MB (122 to 124) |
| With the long file open for 30 s | 679 MB (656 to 692) | 151 MB (150 to 151) |
| With a terminal, without its shell | 215 MB (209 to 217) | 127 MB (126 to 128) |
| With three repositories | 198 MB (197 to 202) | 126 MB (126 to 127) |
| Then after 50 files and much scrolling | 286 MB (281 to 291) | 129 MB (128 to 130) |
| Refreshes of the screen without a new picture, long file | 9.73 % (9.12 to 10.1) | 0 % |
| Longest standstill while scrolling the history | 32.7 ms (24.6 to 33.0) | 18.1 ms (17.8 to 18.5) |
| Processor while scrolling the history | 40.8 % of a core (36.8 to 43.2) | 17.5 % (15.6 to 18.3) |
| The same, long file | 141 % (140 to 147) | 18.2 % (17.2 to 19.3) |
| The same, busy terminal, with what prints | 349 % (340 to 355) | 139 % (138 to 145) |
| Click on the long file until its changes are there | 901 ms (880 to 916) | 214 ms (205 to 227) |
| Key in the terminal until it is seen, half of the keys | 16.6 ms (16.0 to 17.6) | 14.8 ms (13.2 to 15.6) |

Scrolling the history at a normal speed is nearly the same: 99 % of the pictures
came within 18.0 ms on the web page and within 17.7 ms in native. Scrolled fast and
far, the web page stood still for 2.2 s, because it reads the history in pages and
waited for the next one. Native reads all of it in the background.

## Where native is worse

| What | Web | Native |
|---|---|---|
| Processor while idle, in front | 0.46 % of a core (0.37 to 0.54) | 0.82 % (0.72 to 0.83) |
| The same, behind another window | 0.46 % (0.33 to 0.60) | 0.76 % (0.74 to 0.94) |
| The same, minimised | 0.29 % (0.20 to 0.37) | 0.82 % (0.81 to 0.84) |
| Minimised, without the Git that runs once a minute | 0.07 % (0.07 to 0.08) | 0.82 % (0.81 to 0.84) |
| Key in the commit box until it is seen, half of the keys | 11.3 ms (9.52 to 14.0) | 14.6 ms (13.7 to 15.6) |
| Click on a commit until something changes, median | 11.6 ms (11.4 to 11.7) | 14.2 ms (9.20 to 16.7) |
| Click until all details are there, slowest of twelve | 65.7 ms (64.1 to 68.1) | 74.1 ms (69.1 to 152) |

- **Idle**, native keeps its budget, but not by much, and minimised it does as much
  as in front, where the web page does next to nothing.
- **A key in the commit box** is seen 3 ms later in half of the cases. Of the slower
  ones it is the other way round: 90 % are there after 25.5 ms on the web page and
  after 21.5 ms in native.
- **A click** has all its details after the same time in the middle, 63.2 ms and
  63.5 ms. But of 60 clicks in native one took 152 ms and one 117 ms, both in the
  first run; the slowest of 60 on the web page took 68 ms. Both showed a first change
  as quickly as the others, after 19 and 17 ms, so it was the rest of the details that
  came late. Nothing in the data explains it: that run had no more load from other
  programs than the others, and single clicks were not noted with the time of day.
  Whether it happens again is a question for the next measurement.

## Typing

2,000 letters, one every 2 ms, while the history was read again and again: all of
them arrived, in order, in all five runs, in the commit box and in the terminal, in
both interfaces.

Windows Defender worked hard meanwhile: it used 1.0 to 1.1 cores beside the web
interface and 1.6 beside native. That comes from the test and not from the letters.
A branch comes and goes every 0.7 s there, so that the history is read again, and for
each time GitGud starts about 37 processes for Git. Windows Defender looks at every
program that starts. The letters start none, and what is typed is saved two to three times a
second in one small file, however fast somebody types.

A later test had the same letters without the branch, and the branch without the
letters, 18 times each and with pauses in between. The branch cost Windows Defender
4.2 s more than the pauses, give or take 1.3 s, and the letters nothing that could be
told from zero. The computer was busy with other work then, so this shows the cause
but not an amount. Native started Git more often than the web page while letters were
typed at the same time, which fits that there was more to look at; it was not proven
that this is the whole difference.

## The first verdict was wrong

At first the tool called ten of the twelve budgets undecided, because "mouse or
keyboard were used" for one second in every native run. When GPUI activates a window
it makes up a press of the Alt key, so that Windows lets the window come to the
front, and the tool asked Windows only whether there had been any input.

This was proven with a second, separate program that watched the input during four
more starts. Windows marks input a program has made up. All it saw were such presses
of Alt, about 85 ms after each start, no real key and no mouse. The measurement itself
had not noted where input came from, but it fits: runs of the web interface alone had
no input, and those with a native window had exactly one second each.

Without that one mark, and with the limits as they were:

- All runs behind the twelve budgets are quiet, and the budgets are kept. No number
  was changed or measured again for that.
- Of the runs with 50 files, two of five in native are quiet. In the other three
  other programs used between 15.4 and 16.6 percent of the computer for one second;
  the limit is 15.
- No run of the typing part is quiet, in either interface.

The tool now counts only input that no program has made up, and checks that rule
itself. GitGud no longer lets GPUI make up that press at its start.

## What was not measured

- A cold start, the first after Windows has started.
- The load and the memory of the graphics processor.
- The way of a key or the wheel through the keyboard, the mouse and their drivers.
- Other computers, other screens, more than 60 Hz, a separate graphics card,
  Windows with animations, and running on battery.
- Hours of use. "50 files and much scrolling" took about a minute.
- Whether scrolling looks smooth. The numbers say no picture was left out; the rest
  is for eyes.
