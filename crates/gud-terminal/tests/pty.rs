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
