# Is the native interface faster?

GitGud has two interfaces: the web one in `app/ui`, shown by WebView2, and the native
one in `app/native`, drawn with GPUI. They were measured twice: on 25 December 2026,
when only the main screens of the native one were there, to see whether it is worth
going on with, and in the night after that with everything in it. The numbers here
are those of the second time; where the first ones say more, they are named.

**In short:** the native interface keeps all twelve budgets that were set before. It
starts sooner, needs less memory and leaves out no pictures while scrolling. It uses
more of the processor while nothing happens, and half of the keys in the commit box
are seen a little later.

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
  median of the five, with the smallest and the largest in brackets. Only the memory
  after every page was taken once.
- The wheel, clicks and keys were messages to the window. It was checked that the
  same wheel moved both equally far, and that both had opened every file.
- The repositories: a small one, and rust-lang/rust with 352,937 commits. The long
  file has 50,000 changed lines.

The computer: Intel Core i7-13850HX, 64 GB of memory, the graphics of the processor
(Intel UHD Graphics), one screen with 1920 by 1200 pixels at 60 Hz and 125 percent,
Windows 11 with its animations off, on mains.

## Budgets

They were set for the native interface before it was measured.

| What | Budget | Native | First time |
|---|---|---|---|
| Between two pictures while scrolling, 99 %: history | at most 18.67 ms | 17.9 ms | 17.7 ms |
| The same, long file | at most 18.67 ms | 17.9 ms | 17.8 ms |
| The same, a terminal that prints without end | at most 18.67 ms | 17.0 ms | 16.9 ms |
| Work for a picture, 99 %: history | at most 8 ms | 3.14 ms | 3.13 ms |
| The same, long file | at most 8 ms | 2.92 ms | 3.13 ms |
| The same, terminal | at most 8 ms | 2.24 ms | 2.33 ms |
| Commits on the screen after a warm start, small repository | at most 400 ms | 207 ms | 244 ms |
| Private memory, small repository, idle | under half of web, 88.8 MB | 74.8 MB | 75.0 MB |
| Of that in memory at the time (private working set) | under half of web, 59.0 MB | 46.8 MB | 46.9 MB |
| Processor while idle, in front | at most 1 % of a core | 0.68 % | 0.82 % |
| The same, behind another window | at most 1 % of a core | 0.62 % | 0.76 % |
| The same, minimised | at most 1 % of a core | 0.67 % | 0.82 % |

The work for a picture comes from marks inside of the native program and has no
counterpart in the web interface.

## Where native is better

| What | Web | Native |
|---|---|---|
| Start until commits are on the screen, small repository | 438 ms (425 to 455) | 207 ms (206 to 211) |
| The same, 352,937 commits | 2585 ms (2569 to 2588) | 2271 ms (2222 to 2275) |
| Private memory, small repository, idle | 178 MB (175 to 180) | 74.8 MB (74.7 to 74.8) |
| The same, 352,937 commits | 182 MB (181 to 189) | 122 MB |
| With the long file open for 30 s | 685 MB (656 to 687) | 151 MB (150 to 152) |
| With a terminal, without its shell | 207 MB (207 to 216) | 127 MB |
| With three repositories | 195 MB (192 to 195) | 126 MB |
| Then after 50 files and much scrolling | 291 MB (280 to 297) | 129 MB (128 to 129) |
| Small repository with a host, before any page (one run) | 180 MB | 75.8 MB |
| Then after every page was opened once and closed (one run) | 269 MB | 82.9 MB |
| Refreshes of the screen without a new picture, long file | 8.50 % (7.06 to 8.77) | 0 % |
| Longest standstill while scrolling the history | 32.5 ms (32.5 to 32.6) | 18.2 ms (17.9 to 18.8) |
| Processor while scrolling the history | 41.8 % of a core (36.5 to 46.1) | 19.3 % (15.1 to 23.0) |
| The same, long file | 141 % (139 to 142) | 18.8 % (15.6 to 19.8) |
| The same, busy terminal, with what prints | 352 % (336 to 356) | 140 % (133 to 146) |
| Click on the long file until its changes are there | 867 ms (859 to 870) | 190 ms (182 to 193) |
| Click on a commit until all details are there, slowest of twelve | 61.2 ms (60.3 to 62.8) | 50.2 ms (45.5 to 57.6) |
| Key in the terminal until it is seen, half of the keys | 16.7 ms (16.1 to 18.2) | 15.1 ms (13.6 to 15.7) |

Scrolling the history at a normal speed is nearly the same: 99 % of the pictures
came within 18.6 ms on the web page and within 17.9 ms in native. Scrolled fast and
far, the web page stood still for 2.1 s, because it reads the history in pages and
waited for the next one. Native reads all of it in the background.

Every page and dialog was opened once for the memory after all pages, 37 of them,
except for the one of an interactive rebase.

Both started sooner than the first time, so part of that comes from the computer and
not from GitGud.

## Where native is worse

| What | Web | Native |
|---|---|---|
| Processor while idle, in front | 0.37 % of a core (0.31 to 0.39) | 0.68 % (0.60 to 0.71) |
| The same, behind another window | 0.32 % (0.29 to 0.38) | 0.62 % (0.57 to 0.65) |
| The same, minimised | 0.16 % (0.16 to 0.19) | 0.67 % (0.66 to 0.67) |
| Minimised, without the Git that runs once a minute | 0.06 % (0.06 to 0.07) | 0.67 % (0.66 to 0.67) |
| Key in the commit box until it is seen, half of the keys | 10.8 ms (10.3 to 12.6) | 16.0 ms (14.6 to 17.0) |

- **Idle**, native keeps its budget and needs less than the first time, but minimised
  it does as much as in front, where the web page does next to nothing.
- **A key in the commit box** is seen 5 ms later in half of the cases. Of the slower
  ones it is the other way round: 90 % are there after 31.4 ms on the web page and
  after 22.6 ms in native.
- **Two slow clicks** of the first time, 152 and 117 ms until all details of a commit
  were there, did not come again: the slowest of 60 took 57.6 ms. What they came from
  was never found.

## Typing

2,000 letters, one every 2 ms, while the history was read again and again: all of
them arrived, in order, in all five runs, in the commit box and in the terminal, in
both interfaces.

Windows Defender worked hard meanwhile, so nine of these ten runs count as disturbed.
It used about 0.8 cores beside the web interface and 1.0 beside native. That comes
from the test and not from the letters. A branch comes and goes every 0.7 s there, so
that the history is read again, and GitGud starts Git for that, about 37 processes
each time when it was counted after the first measurement. Windows Defender looks at
every program that starts. The letters start none, and what is typed is saved two to
three times a second in one small file, however fast somebody types.

A later test had the same letters without the branch, and the branch without the
letters, 18 times each and with pauses in between. The branch cost Windows Defender
4.2 s more than the pauses, give or take 1.3 s, and the letters nothing that could be
told from zero. The computer was busy with other work then, so this shows the cause
but not an amount. Native started Git more often than the web page while letters were
typed at the same time, which fits that there was more to look at; it was not proven
that this is the whole difference.

## The first verdict was wrong

This is about the first time. The tool then called ten of the twelve budgets
undecided, because "mouse or keyboard were used" for one second in every native run.
When GPUI activates a window it makes up a press of the Alt key, so that Windows lets
the window come to the front, and the tool asked Windows only whether there had been
any input.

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
itself. GitGud no longer lets GPUI make up that press at its start. The second time
no run was marked for input, and none but those of the typing part for other programs.

## What was not measured

- A cold start, the first after Windows has started.
- The load and the memory of the graphics processor.
- The way of a key or the wheel through the keyboard, the mouse and their drivers.
- Other computers, other screens, more than 60 Hz, a separate graphics card,
  Windows with animations, and running on battery.
- Hours of use. "50 files and much scrolling" took about a minute.
- Whether scrolling looks smooth. The numbers say no picture was left out; the rest
  is for eyes.
