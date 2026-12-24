//! Hermetic PTY integration tests. Generous upper
//! bounds, no timing assertions tighter than the shell itself.

use std::time::{Duration, Instant};

use gud_terminal::{default_shell, Output, PtySession, SpawnOpts};

/// Read until `needle` appears in the accumulated byte stream, or the
/// 5s bound elapses. Returns whether it was found.
fn read_until(session: &PtySession, needle: &[u8]) -> bool {
    let start = Instant::now();
    let bound = Duration::from_secs(5);
    let mut acc: Vec<u8> = Vec::new();
    while start.elapsed() < bound {
        match session.recv(Duration::from_millis(200)) {
            Some(Output::Data(chunk)) => {
                acc.extend_from_slice(&chunk);
                if acc.windows(needle.len()).any(|w| w == needle) {
                    return true;
                }
            }
            Some(Output::Eof) => break,
            None => {}
        }
    }
    false
}

fn wait_for_eof(session: &PtySession) -> bool {
    let start = Instant::now();
    let bound = Duration::from_secs(5);
    while start.elapsed() < bound {
        if let Some(Output::Eof) = session.recv(Duration::from_millis(200)) {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn echo_opts(text: &str) -> SpawnOpts {
    SpawnOpts {
        cols: 80,
        rows: 24,
        cwd: None,
        shell: Some("cmd.exe".to_string()),
        args: vec!["/c".to_string(), "echo".to_string(), text.to_string()],
    }
}

#[cfg(unix)]
fn echo_opts(text: &str) -> SpawnOpts {
    SpawnOpts {
        cols: 80,
        rows: 24,
        cwd: None,
        shell: Some("/bin/sh".to_string()),
        args: vec!["-c".to_string(), format!("echo {text}")],
    }
}

#[test]
fn spawn_streams_command_output_and_then_exits() {
    let session = PtySession::spawn(echo_opts("gud-hello")).expect("pty spawn");
    assert!(session.pid().is_some());
    assert!(read_until(&session, b"gud-hello"), "command output must reach recv()");
    assert!(wait_for_eof(&session), "one-shot command must signal Eof after its output");
    // Eof is sticky.
    assert!(matches!(session.recv(Duration::ZERO), Some(Output::Eof)));
}

#[cfg(windows)]
#[test]
fn kill_terminates_a_long_running_shell() {
    let opts = SpawnOpts {
        shell: Some("cmd.exe".to_string()),
        args: vec![
            "/c".to_string(),
            "ping".to_string(),
            "-n".to_string(),
            "30".to_string(),
            "127.0.0.1".to_string(),
        ],
        ..SpawnOpts::default()
    };
    let session = PtySession::spawn(opts).expect("pty spawn");
    session.kill().expect("kill");
    assert!(wait_for_eof(&session), "killed shell must signal Eof");
}

#[cfg(unix)]
#[test]
fn kill_terminates_a_long_running_shell() {
    let opts = SpawnOpts {
        shell: Some("/bin/sh".to_string()),
        args: vec!["-c".to_string(), "sleep 30".to_string()],
        ..SpawnOpts::default()
    };
    let session = PtySession::spawn(opts).expect("pty spawn");
    session.kill().expect("kill");
    assert!(wait_for_eof(&session), "killed shell must signal Eof");
}

#[test]
fn resize_is_accepted_while_running() {
    #[cfg(windows)]
    let opts = SpawnOpts {
        shell: Some("cmd.exe".to_string()),
        args: vec![
            "/c".to_string(),
            "ping".to_string(),
            "-n".to_string(),
            "10".to_string(),
            "127.0.0.1".to_string(),
        ],
        ..SpawnOpts::default()
    };
    #[cfg(unix)]
    let opts = SpawnOpts {
        shell: Some("/bin/sh".to_string()),
        args: vec!["-c".to_string(), "sleep 10".to_string()],
        ..SpawnOpts::default()
    };
    let session = PtySession::spawn(opts).expect("pty spawn");
    session.resize(100, 30).expect("resize");
    session.resize(120, 40).expect("second resize");
    session.kill().ok();
}

#[test]
fn send_round_trips_through_the_shell() {
    // Interactive shell + explicit echo command; the shell echoes input,
    // so the typed text must come back through recv. Generous bound:
    // shell startup on slow CI can take a moment.
    let opts = SpawnOpts { shell: gud_terminal::default_shell(), ..SpawnOpts::default() };
    let session = PtySession::spawn(opts).expect("pty spawn");
    session.send(b"echo gud-input\r").expect("send");
    let got = read_until(&session, b"gud-input");
    session.kill().ok();
    assert!(got, "typed input must echo back through the PTY");
}

/// Windows asks where the cursor is, and `PtySession` answers. A terminal that
/// saw the question would answer again, and Windows then swallows the first key.
#[cfg(windows)]
#[test]
fn the_question_that_was_answered_is_not_passed_on() {
    let session = PtySession::spawn(echo_opts("gud-hello")).expect("pty spawn");
    let mut output = Vec::new();
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        match session.recv(Duration::from_millis(200)) {
            Some(Output::Data(chunk)) => output.extend(chunk),
            Some(Output::Eof) => break,
            None => {}
        }
    }
    let output = String::from_utf8_lossy(&output);
    assert!(output.contains("gud-hello"), "{output:?}");
    assert!(!output.contains("\x1b[6n"), "{output:?}");
}

#[test]
fn default_shell_resolves_on_this_platform() {
    assert!(default_shell().is_some());
}

#[cfg(windows)]
fn cmd(line: &str) -> SpawnOpts {
    let args = ["/d", "/q", "/c", line].map(str::to_string).to_vec();
    SpawnOpts { shell: Some("cmd.exe".to_string()), args, ..SpawnOpts::default() }
}

/// All output up to the end.
#[cfg(windows)]
fn read_all(session: &PtySession) -> Vec<u8> {
    let (start, mut all) = (Instant::now(), Vec::new());
    while start.elapsed() < Duration::from_secs(20) {
        match session.recv(Duration::from_millis(200)) {
            Some(Output::Data(chunk)) => all.extend(chunk),
            Some(Output::Eof) => return all,
            None => {}
        }
    }
    panic!("the session did not end");
}

/// A terminal that answers it again gives the shell a key nobody pressed,
/// and PowerShell then swallowed the first character typed.
#[cfg(windows)]
#[test]
fn the_consoles_cursor_question_is_not_passed_on() {
    let session = PtySession::spawn(cmd("echo gud-hello")).expect("pty spawn");
    let all = read_all(&session);
    assert!(all.windows(9).any(|w| w == b"gud-hello"));
    assert!(!all.windows(4).any(|w| w == b"\x1b[6n"), "{}", String::from_utf8_lossy(&all));
}

#[cfg(windows)]
#[test]
fn the_exit_code_is_known_with_the_end() {
    // 259 is what Windows reports for a program that still runs.
    for code in [0, 7, 259] {
        let session = PtySession::spawn(cmd(&format!("exit {code}"))).expect("pty spawn");
        read_all(&session);
        assert_eq!(session.exit_code(), Some(code));
    }
    let session = PtySession::spawn(cmd("ping -n 30 127.0.0.1 >nul")).expect("pty spawn");
    assert_eq!(session.exit_code(), None);
}

#[cfg(windows)]
#[test]
fn kill_ends_a_session_whose_output_nobody_reads() {
    let dir = tempfile::tempdir().unwrap();
    // Eight times what the queue holds.
    std::fs::write(
        dir.path().join("big.txt"),
        "0123456789abcdef0123456789abcdef0123456789abcde\n".repeat(700_000),
    )
    .unwrap();
    let opts = SpawnOpts { cwd: Some(dir.path().to_path_buf()), ..cmd("type big.txt") };
    let session = PtySession::spawn(opts).expect("pty spawn");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(session.exit_code(), None, "the program should wait for its output to be read");
    let start = Instant::now();
    session.kill().expect("kill");
    assert!(read_all(&session).is_empty(), "what nobody read is given up");
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
}

/// The shell's own programs end with the console, so none is left behind.
#[cfg(windows)]
#[test]
fn kill_ends_what_the_shell_runs() {
    let dir = tempfile::tempdir().unwrap();
    let script = "@for /L %%i in (1,1,20) do @(echo x>>alive.txt & ping -n 2 127.0.0.1 >nul)\r\n";
    std::fs::write(dir.path().join("inner.cmd"), script).unwrap();
    let opts = SpawnOpts { cwd: Some(dir.path().to_path_buf()), ..cmd("cmd /d /q /c .\\inner.cmd") };
    let session = PtySession::spawn(opts).expect("pty spawn");
    let size = || std::fs::metadata(dir.path().join("alive.txt")).map_or(0, |file| file.len());
    let start = Instant::now();
    while size() == 0 && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(size() > 0, "the inner shell never ran");
    session.kill().expect("kill");
    read_all(&session);
    let left = size();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(size(), left, "the inner shell still runs");
}

#[cfg(windows)]
#[test]
fn a_blank_shell_means_the_default_one() {
    let session = PtySession::spawn(SpawnOpts { shell: Some(" ".into()), ..SpawnOpts::default() });
    session.expect("pty spawn").kill().expect("kill");
}

/// A program that reads lines, as shells do, and answers each. The test below
/// starts it in a console.
#[cfg(windows)]
#[test]
#[ignore = "waits for lines; the next test starts it"]
fn answers_each_line() {
    println!("ready");
    for line in std::io::stdin().lines() {
        println!("<{}>", line.unwrap());
    }
}

/// Now and then Windows' console did not tell a program about Enter that came
/// right behind text. It waited until the next key was pressed.
#[cfg(windows)]
#[test]
fn enter_right_behind_text_is_noticed_without_another_key() {
    let answered = |turns: u32| {
        let program = std::env::current_exe().unwrap().display().to_string();
        let args = ["--ignored", "--exact", "--nocapture", "answers_each_line"].map(String::from).to_vec();
        let session = PtySession::spawn(SpawnOpts { shell: Some(program), args, ..SpawnOpts::default() });
        let session = session.expect("pty spawn");
        assert!(read_until(&session, b"ready"));
        for turn in 0..turns {
            // It happens when Enter comes in the moment in which the program
            // has read the text and begins to wait.
            session.send(format!("{turn}").as_bytes()).unwrap();
            let pause = Duration::from_micros(u64::from(turn * 7 % 100));
            let start = Instant::now();
            while start.elapsed() < pause {}
            session.send(b"\r").unwrap();
            assert!(read_until(&session, format!("<{turn}>").as_bytes()), "line {turn} was left waiting");
        }
    };
    std::thread::scope(|scope| (0..4).for_each(|_| drop(scope.spawn(|| answered(3_000)))));
}
