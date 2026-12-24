//! Records what programs print in Windows' console, for `tests/reference`.
//!
//! `cargo run -p gud-screen --example record -- <empty folder> <sessions folder>`
//!
//! The first folder is for a small repository and other files the programs
//! work with. It needs git with vim and less, as Git for Windows has them.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use gud_terminal::{Output, PtySession, SpawnOpts};

// vim runs without a swap file (-n): the warning about one that was left names
// the user and the computer.

/// A name, the shell with its arguments, and what is typed, piece by piece,
/// each time the output has stopped.
type Session<'a> = (&'a str, &'a [&'a str], &'a [&'a str]);

const CMD: &[&str] = &[
    "cmd.exe",
    "/d",
    "/q",
    "/k",
    "chcp 65001>nul & prompt $$$s& set TERM=xterm-256color& set PATH=%PATH%;{tools}",
];
const POWERSHELL: &[&str] = &[
    "powershell.exe",
    "-NoLogo",
    "-NoProfile",
    "-NoExit",
    "-Command",
    "Set-PSReadLineOption -HistorySaveStyle SaveNothing; function prompt { 'PS> ' }",
];

const SESSIONS: &[Session] = &[
    ("git-log", CMD, &["git --no-pager log --color\r"]),
    ("git-log-graph", CMD, &["git --no-pager log --color --graph --oneline --decorate --all\r"]),
    ("git-log-patch", CMD, &["git --no-pager log --color -p --stat\r"]),
    ("git-log-less", CMD, &["git log --color\r", " ", " ", "b", "/line\r", "n"]),
    ("git-log-less-left", CMD, &["git log --color\r", " ", "q", "echo after\r"]),
    ("git-status", CMD, &["git status\r", "git status --short --branch\r"]),
    ("git-diff-words", CMD, &["git --no-pager diff --color --color-words\r"]),
    ("git-blame", CMD, &["git --no-pager blame --color-lines --color-by-age poem.txt\r"]),
    ("git-add-patch", CMD, &["git add -p\r", "?\r", "y\r", "s\r", "n\r", "q\r", "git reset -q\r"]),
    ("git-branches", CMD, &["git branch -avv --color\r", "git stash list\r", "git remote -v\r"]),
    ("git-unknown", CMD, &["git comit\r"]),
    ("git-rebase-vim", CMD, &["git stash -q\r", "git rebase -i HEAD~3\r", "jcwsquash\x1b", ":cq\r", "git stash pop -q\r"]),
    ("vim", CMD, &["vim -u NONE -N -n poem.txt\r", "jjdd", "p", "inew text \x1b", "/line\r", "n"]),
    (
        "vim-colours",
        CMD,
        &["vim -u NONE -N -n -c \"syntax on\" -c \"set number hlsearch cursorline\" code.c\r", "/int\r", "\x06", "\x02", "G"],
    ),
    (
        "vim-windows",
        CMD,
        &["vim -u NONE -N -n code.c\r", ":vsplit poem.txt\r", ":split\r", "\x17j", "5\x05", "\x17l", "3\x05", "ihello\r\rx\x1b"],
    ),
    ("vim-left", CMD, &["vim -u NONE -N -n wide.txt\r", "Go日本\x1b", "x", ":q!\r", "echo after\r"]),
    ("less", CMD, &["less long.txt\r", "\x1b[B\x1b[B", " ", "G", "g", "/77\r"]),
    ("less-wide", CMD, &["less -R wide.txt\r", " ", "k", "k"]),
    ("cmd-editing", CMD, &["echo one two three", "\x1b[D\x1b[D\x1b[D\x1b[D\x1b[D", "\x7f\x7f", "NEW", "\x1b[H", "\x1b[F", "\r", "\x1b[A"]),
    (
        "cmd-long-line",
        CMD,
        &[
            "echo 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 end",
            "\x7f\x7f\x7f\x7f",
            "\x1b[H",
            "\r",
        ],
    ),
    ("cmd-clear", CMD, &["dir /b\r", "cls\r", "echo after\r"]),
    ("cmd-many-lines", CMD, &["for /l %i in (1,1,200) do @echo line %i\r"]),
    ("cmd-colours", CMD, &["type colours.txt\r"]),
    ("cmd-attributes", CMD, &["type attributes.txt\r"]),
    ("cmd-wide", CMD, &["type wide.txt\r"]),
    ("cmd-wrapped", CMD, &["type long.txt\r"]),
    ("cmd-tabs", CMD, &["type tabs.txt\r"]),
    (
        "powershell-editing",
        POWERSHELL,
        &["Get-ChildItem -Name | Where-Object { $_ -like '*.txt' }", "\x1b[D\x1b[D\x1b[D", "x", "\x7f", "\r", "\x1b[A", "\x1b", "1..3 | % { \"n $_\" }\r"],
    ),
    ("powershell-error", POWERSHELL, &["Get-Nothing 'at all'\r", "Write-Host -ForegroundColor Green -BackgroundColor DarkBlue yes\r"]),
    ("powershell-completion", POWERSHELL, &["Get-Ch", "\t", " ", "\x1b", "Set-PSReadLineKeyHandler -Key Tab -Function MenuComplete\r", "Get-I", "\t", "\t", "\x1b[C"]),
    ("powershell-search", POWERSHELL, &["echo first\r", "echo second\r", "\x12", "fir"]),
    (
        "powershell-progress",
        POWERSHELL,
        &["1..4 | % { Write-Progress -Activity Working -Status $_ -PercentComplete ($_*25); sleep -Milliseconds 150 }; 'done'\r"],
    ),
];

fn main() {
    // What the computer it runs on is set up with must not show.
    for name in ["GIT_EDITOR", "GIT_PAGER", "PAGER", "LESS", "EDITOR", "VISUAL"] {
        std::env::remove_var(name);
    }
    let folders: Vec<_> = std::env::args_os().skip(1).collect();
    let [work, sessions] = folders.as_slice() else { panic!("record <empty folder> <sessions folder>") };
    let (work, sessions) = (Path::new(work), Path::new(sessions));
    prepare(work);
    for (name, program, keys) in SESSIONS {
        let bytes = record(work, program, keys);
        println!("{name}: {} bytes", bytes.len());
        std::fs::write(sessions.join(format!("{name}.bin")), bytes).unwrap();
    }
}

fn record(work: &Path, program: &[&str], keys: &[&str]) -> Vec<u8> {
    let (shell, args) = program.split_first().unwrap();
    // Where Git for Windows has vim and less, which are not on the path.
    let git = Command::new("git").arg("--exec-path").output().unwrap();
    let git = String::from_utf8(git.stdout).unwrap();
    let tools = Path::new(git.trim()).ancestors().nth(3).unwrap().join("usr/bin");
    let tools = tools.display().to_string().replace('/', "\\");
    let session = PtySession::spawn(SpawnOpts {
        cols: 80,
        rows: 24,
        cwd: Some(work.to_owned()),
        shell: Some((*shell).into()),
        args: args.iter().map(|arg| arg.replace("{tools}", &tools)).collect(),
    })
    .unwrap();
    let mut bytes = Vec::new();
    // PowerShell thinks for a while now and then.
    let quiet = Duration::from_millis(if *shell == "cmd.exe" { 500 } else { 1500 });
    pause(&session, &mut bytes, Duration::from_millis(1500));
    for keys in keys {
        session.send(keys.as_bytes()).unwrap();
        pause(&session, &mut bytes, quiet);
    }
    session.kill().unwrap();
    bytes
}

/// Takes output until none has come for `quiet`.
fn pause(session: &PtySession, bytes: &mut Vec<u8>, quiet: Duration) {
    while let Some(Output::Data(more)) = session.recv(quiet) {
        bytes.extend(more);
    }
}

fn prepare(work: &Path) {
    let write = |name: &str, text: String| std::fs::write(work.join(name), text).unwrap();
    let git = |args: &[&str], day: u32| {
        let date = format!("2026-01-{day:02}T12:00:00Z");
        let status = Command::new("git")
            .current_dir(work)
            .args([
                "-c",
                "user.name=Someone",
                "-c",
                "user.email=someone@example.com",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    let poem = |changed: u32| {
        (1..=40)
            .map(|line| {
                format!(
                    "{} line {line} of a poem{}\n",
                    if line % 9 == changed { "Another" } else { "This is" },
                    ""
                )
            })
            .collect::<String>()
    };
    git(&["init", "-q", "-b", "main"], 1);
    for (name, value) in [
        ("user.name", "Someone"),
        ("user.email", "someone@example.com"),
        ("core.pager", "less"),
        ("core.editor", "vim -u NONE -N -n"),
        ("core.autocrlf", "false"),
    ] {
        git(&["config", name, value], 1);
    }
    write(
        "code.c",
        (1..=30)
            .map(|at| {
                format!("/* number {at} */\nint f{at}(int x) {{\n    return x + {at}; // \"text\"\n}}\n")
            })
            .collect(),
    );
    write(
        "wide.txt",
        (1..=30)
            .map(|at| {
                format!(
                    "{at} 日本語のテキスト and ação, e\u{301}, 한국어, Ελληνικά, │├─ {}\n",
                    "漢字".repeat(at % 24)
                )
            })
            .collect(),
    );
    write("long.txt", (1..=60).map(|at| format!("{at}: {}\n", "0123456789".repeat(at % 25))).collect());
    write("tabs.txt", "a\tb\tc\n\tindented\n1234567\tx\n12345678\ty\n".repeat(4));
    let mut colours = String::new();
    for (at, end) in (0..256).map(|at| (at, if at % 16 == 15 { "\x1b[0m\n" } else { "" })) {
        colours += &format!("\x1b[38;5;{at}mA\x1b[48;5;{at}m \x1b[0m{end}");
    }
    for at in 0..8 {
        colours += &format!("\x1b[3{at}m3{at} \x1b[1mbold\x1b[0m \x1b[9{at}m9{at}\x1b[0m \x1b[4{at}m4{at}\x1b[7minv\x1b[0m \x1b[10{at}mhigh\x1b[0m\n");
    }
    colours += &(0..70).map(|at| format!("\x1b[48;2;{};{};90m ", at * 3, 255 - at * 3)).collect::<String>();
    write("colours.txt", colours + "\x1b[0m\n");
    let attributes =
        [1, 2, 3, 4, 7, 8, 9, 21].map(|at| format!("\x1b[{at}mattribute {at}\x1b[0m plain\n")).concat();
    write(
        "attributes.txt",
        attributes + "\x1b[1;3;4;9;31;44mall\x1b[22mless\x1b[24;29mless\x1b[23;39;49mnone\x1b[0m\n",
    );
    for day in 1..=12 {
        write("poem.txt", poem(day % 9));
        git(&["add", "-A"], day);
        let message = format!("Change line {day} of the poem\n\nThis one says why, in a line that is a little longer than others.");
        git(&["commit", "-q", "-m", &message], day);
        if day == 6 {
            git(&["branch", "topic/older"], day);
            git(&["tag", "v1.0"], day);
        }
    }
    git(&["switch", "-q", "topic/older"], 13);
    write("other.txt", "one\n".into());
    git(&["add", "-A"], 13);
    git(&["commit", "-q", "-m", "Add another file"], 13);
    git(&["switch", "-q", "main"], 14);
    git(&["merge", "-q", "--no-edit", "topic/older"], 14);
    write("poem.txt", poem(5).replace("line 3 ", "line three ").replace("line 30 ", "line thirty "));
    write("new.txt", "not added\n".into());
}
