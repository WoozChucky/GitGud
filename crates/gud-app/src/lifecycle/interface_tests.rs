use std::time::Duration;

use super::*;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MINUTE: Duration = Duration::from_secs(60);

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

/// Native is chosen, there, and may start.
fn native(runs: &NativeRuns) -> Facts<'_> {
    Facts {
        chosen: Some(Interface::Native),
        forced: None,
        installed: true,
        imported: true,
        webview_profile: true,
        runs,
        now: now(),
    }
}

fn opens(facts: &Facts) -> (Interface, Reason) {
    let Decision { interface, reason } = decide(facts);
    (interface, reason)
}

/// Runs of 0.2.0 on one graphics card that ended badly: how long ago, and how
/// far they had come.
fn runs(failures: &[(Duration, Stage)]) -> NativeRuns {
    let mut runs = NativeRuns::default().known_to("0.2.0", String::new);
    for (ago, stage) in failures {
        runs.failed(*stage, "70", "card / 1", now() - *ago);
    }
    runs
}

#[test]
fn web_opens_unless_native_was_chosen() {
    let none = NativeRuns::default();
    let facts = native(&none);
    assert_eq!(opens(&facts), (Interface::Native, Reason::Chosen));
    assert_eq!(opens(&Facts { chosen: None, ..facts }), (Interface::Web, Reason::Default));
    let facts = native(&none);
    assert_eq!(opens(&Facts { chosen: Some(Interface::Web), ..facts }), (Interface::Web, Reason::Chosen));
}

#[test]
fn without_a_native_program_web_opens() {
    let none = NativeRuns::default();
    assert_eq!(opens(&Facts { installed: false, ..native(&none) }), (Interface::Web, Reason::NotInstalled));
    let forced = Facts { forced: Some(Interface::Native), installed: false, ..native(&none) };
    assert_eq!(opens(&forced), (Interface::Web, Reason::NotInstalled));
}

#[test]
fn a_forced_interface_wins_for_this_start() {
    let paused = runs(&[(MINUTE, Stage::Starting), (MINUTE, Stage::Starting)]);
    let facts = Facts { forced: Some(Interface::Web), ..native(&paused) };
    assert_eq!(opens(&facts), (Interface::Web, Reason::Forced));
    // Whoever asks for native wants to see it fail, too.
    for chosen in [None, Some(Interface::Web), Some(Interface::Native)] {
        let facts = Facts { chosen, forced: Some(Interface::Native), imported: false, ..native(&paused) };
        assert_eq!(opens(&facts), (Interface::Native, Reason::Forced));
    }
}

#[test]
fn web_opens_once_more_to_hand_over_what_it_remembers() {
    let none = NativeRuns::default();
    assert_eq!(opens(&Facts { imported: false, ..native(&none) }), (Interface::Web, Reason::NotImported));
    // Web was never used on this computer.
    let facts = Facts { imported: false, webview_profile: false, ..native(&none) };
    assert_eq!(opens(&facts), (Interface::Native, Reason::Chosen));
}

#[test]
fn native_pauses_after_two_starts_in_a_row_that_failed() {
    let paused = |runs: &NativeRuns| opens(&native(runs)) == (Interface::Web, Reason::Paused);
    assert!(!paused(&runs(&[(MINUTE, Stage::Starting)])));
    assert!(paused(&runs(&[(DAY * 30, Stage::Starting), (MINUTE, Stage::Starting)])), "however long between");
    assert!(!paused(&runs(&[(MINUTE * 2, Stage::Starting), (MINUTE, Stage::Ready)])));
    // The second one started, and only then ended badly.
    let started = [(DAY * 30, Stage::Starting), (DAY * 29, Stage::Ready), (MINUTE, Stage::Starting)];
    assert!(!paused(&runs(&started)));
    // One that worked in between.
    let mut worked = runs(&[(MINUTE * 3, Stage::Starting)]);
    worked.became_ready();
    worked.failed(Stage::Starting, "70", "card / 1", now() - MINUTE);
    assert!(!paused(&worked));
}

#[test]
fn native_pauses_after_three_bad_endings_in_a_day() {
    let paused = |runs: &NativeRuns| opens(&native(runs)) == (Interface::Web, Reason::Paused);
    let ready = |ago| (ago, Stage::Ready);
    assert!(!paused(&runs(&[ready(MINUTE * 2), ready(MINUTE)])));
    assert!(paused(&runs(&[ready(DAY - MINUTE), ready(MINUTE * 2), ready(MINUTE)])));
    assert!(!paused(&runs(&[ready(DAY + MINUTE * 2), ready(MINUTE * 2), ready(MINUTE)])));
    assert!(paused(&runs(&[ready(MINUTE * 3), (MINUTE * 2, Stage::Starting), (MINUTE, Stage::Stable)])));
    // Noted while the clock was wrong, or damaged.
    let mut future = runs(&[ready(MINUTE), ready(MINUTE)]);
    future.failures.push(Failure { at: u64::MAX, reason: String::new(), stage: Stage::Ready });
    assert!(!paused(&future));
    // It does not try again just because a day went by.
    let later = runs(&[ready(DAY * 9), ready(DAY * 9 - MINUTE), ready(DAY * 9 - MINUTE * 2)]);
    assert!(paused(&later));
}

/// Native that fails at every other start is as unusable.
#[test]
fn starts_that_work_in_between_hide_no_failures() {
    let mut runs = runs(&[]);
    for (ago, reason) in [(3, Reason::Chosen), (2, Reason::Chosen), (1, Reason::Paused)] {
        runs.became_ready();
        runs.failed(Stage::Starting, "70", "card / 1", now() - MINUTE * 60 * ago);
        assert_eq!(opens(&native(&runs)).1, reason, "{ago} hours ago");
    }
}

#[test]
fn a_new_version_or_driver_ends_the_pause() {
    let paused = || runs(&[(MINUTE, Stage::Starting), (MINUTE, Stage::Starting)]);
    let same = paused().known_to("0.2.0", || "card / 1".into());
    assert_eq!(opens(&native(&same)), (Interface::Web, Reason::Paused));
    for known in [
        paused().known_to("0.2.1", || panic!("no need to look at the driver")),
        paused().known_to("0.2.0", || "card / 2".into()),
    ] {
        assert_eq!(opens(&native(&known)), (Interface::Native, Reason::Chosen));
        assert_eq!(known.failures, []);
    }
    // Looking at the driver takes time, and nothing is paused here.
    let one =
        runs(&[(MINUTE, Stage::Starting)]).known_to("0.2.0", || panic!("no need to look at the driver"));
    assert_eq!(one.failures.len(), 1);
    if cfg!(windows) {
        assert!(graphics().contains(" / "), "{}", graphics());
    }
}

#[test]
fn only_what_is_kept_of_failures_is_needed() {
    let many = runs(&[(MINUTE, Stage::Ready); 50]);
    assert_eq!(many.failures.len(), 10);
    let text = serde_json::to_string(&many).unwrap();
    assert_eq!(serde_json::from_str::<NativeRuns>(&text).unwrap(), many);
}

/// The files, in a folder of their own.
#[test]
fn damaged_files_mean_the_usual_interface() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    let write = |name: &str, text: &[u8]| std::fs::write(folder.path().join(name), text).unwrap();
    assert_eq!((files.chosen(), files.imported(), files.runs()), (None, false, NativeRuns::default()));

    let texts: [&[u8]; 9] =
        [b"", b"{", b"\0\0\0\0", b"\xff\xfe", b"[]", b"null", b"\"native\"", b"{\"interface\": 1}", b"{}"];
    for text in texts {
        for name in [CHOICE, UI_STATE, RUNS] {
            write(name, text);
        }
        let read = (files.chosen(), files.imported(), files.runs());
        assert_eq!(read, (None, false, NativeRuns::default()), "{}", String::from_utf8_lossy(text));
    }
    write(CHOICE, b"{\"interface\": \"hologram\"}");
    assert_eq!(files.chosen(), None);
    write(CHOICE, b"{\"interface\": \"native\", \"more\": [1]}");
    assert_eq!(files.chosen(), Some(Interface::Native));
    write(UI_STATE, b"{\"imported\": \"yes\"}");
    assert!(!files.imported());
    write(UI_STATE, b"{\"version\": 7, \"imported\": true, \"values\": {\"gg.x\": null}}");
    assert!(files.imported());
}

/// The files and the program folder of a real start.
#[test]
fn a_start_goes_by_what_it_finds() {
    let config = tempfile::tempdir().unwrap();
    let is_there = std::cell::Cell::new(false);
    let files = Files(config.path().into());
    let start = |forced, profile: bool, version: &str| {
        let Decision { interface, reason } = files.decide(forced, || is_there.get(), || profile, version);
        (interface, reason)
    };
    assert_eq!(start(None, true, "0.2.0"), (Interface::Web, Reason::Default));
    std::fs::write(config.path().join(CHOICE), r#"{"interface": "native"}"#).unwrap();
    assert_eq!(start(None, false, "0.2.0"), (Interface::Web, Reason::NotInstalled));
    is_there.set(true);
    assert_eq!(start(None, false, "0.2.0"), (Interface::Native, Reason::Chosen));
    assert_eq!(start(Some(Interface::Web), false, "0.2.0"), (Interface::Web, Reason::Forced));

    assert_eq!(start(None, true, "0.2.0"), (Interface::Web, Reason::NotImported));
    std::fs::write(config.path().join(UI_STATE), r#"{"imported": true}"#).unwrap();
    assert_eq!(start(None, true, "0.2.0"), (Interface::Native, Reason::Chosen));

    let mut runs = files.runs().known_to("0.2.0", String::new);
    for _ in 0..2 {
        runs.failed(Stage::Starting, "70", &graphics(), SystemTime::now());
    }
    files.save_runs(&runs).unwrap();
    assert_eq!(start(None, true, "0.2.0"), (Interface::Web, Reason::Paused));
    assert_eq!(start(Some(Interface::Native), true, "0.2.0"), (Interface::Native, Reason::Forced));
    assert_eq!(start(None, true, "0.2.1"), (Interface::Native, Reason::Chosen));

    std::fs::write(config.path().join(CHOICE), r#"{"interface": "web"}"#).unwrap();
    let web = files.decide(None, || panic!("not for web"), || panic!("nor this"), "0.2.0");
    assert_eq!(web, Decision { interface: Interface::Web, reason: Reason::Chosen });
}

#[test]
fn a_new_choice_ends_the_pause() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    let paused = runs(&[(MINUTE, Stage::Starting), (MINUTE, Stage::Starting)]);
    files.save_runs(&paused).unwrap();
    assert_eq!(files.runs(), paused);
    files.choose(Interface::Native).unwrap();
    assert_eq!((files.chosen(), files.runs()), (Some(Interface::Native), NativeRuns::default()));
    assert_eq!(std::fs::read_to_string(folder.path().join(CHOICE)).unwrap(), r#"{"interface":"native"}"#);
    files.choose(Interface::Web).unwrap();
    assert_eq!(files.chosen(), Some(Interface::Web));

    // And what ended before the choice does not count after it.
    crashes(&files, Stage::Starting);
    files.choose(Interface::Native).unwrap();
    assert_eq!(
        files.known_runs("0.2.0", alive::sign_in),
        NativeRuns::default().known_to("0.2.0", String::new)
    );
}

#[test]
fn control_arguments_are_taken_out() {
    use Interface::{Native, Web};
    for (args, forced, left) in [
        (&[][..], None, &[][..]),
        (&["C:\\a b", "gitgud://repo/x"], None, &["C:\\a b", "gitgud://repo/x"]),
        (&["--interface", "web", "C:\\x"], Some(Web), &["C:\\x"]),
        (&["C:\\x", "--interface=native"], Some(Native), &["C:\\x"]),
        (&["--interface", "native", "--interface", "web"], Some(Web), &[]),
        // Not a value it could mean: a folder stays one.
        (&["--interface", "C:\\x"], None, &["C:\\x"]),
        (&["--interface=x", "web"], None, &["web"]),
        (&["web", "--interface"], None, &["web"]),
        (&["--updated", "C:\\x"], None, &["C:\\x"]),
    ] {
        let all = |args: &[&str]| -> Vec<OsString> {
            ["gitgud.exe"].iter().chain(args).map(OsString::from).collect()
        };
        let mut given = all(args);
        assert_eq!(take_arguments(&mut given), forced, "{args:?}");
        assert_eq!(given, all(left), "{args:?}");
    }
}

/// What the web interface gets to know, and whether it has an answer.
fn state(files: &Files, installed: Result<(), NotInstalled>, answered: bool) -> InterfaceState {
    files.state(Interface::Web, installed, answered, "0.2.0")
}

#[test]
fn the_offer_comes_until_it_is_answered() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    let expected = InterfaceState {
        running: Interface::Web,
        chosen: Interface::Web,
        installed: true,
        paused: false,
        failure: None,
        offer: true,
    };
    for _ in 0..2 {
        assert_eq!(state(&files, Ok(()), false), expected);
    }
    assert_eq!(state(&files, Ok(()), true), InterfaceState { offer: false, ..expected });
    // Whoever has it needs no offer.
    assert!(!files.state(Interface::Native, Ok(()), false, "0.2.0").offer);
}

#[test]
fn an_explicit_choice_of_web_is_an_answer() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    for choice in [Interface::Web, Interface::Native] {
        files.choose(choice).unwrap();
        let state = state(&files, Ok(()), false);
        assert_eq!((state.chosen, state.offer), (choice, false));
    }
}

#[test]
fn no_offer_when_native_failed_or_is_missing() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    let missing = state(&files, Err(NotInstalled::Missing), false);
    assert_eq!((missing.installed, missing.offer, missing.failure), (false, false, None), "nobody wants it");

    files.native_failed(Stage::Starting, "nothing can be drawn", "0.2.0").unwrap();
    let failed = state(&files, Ok(()), false);
    assert_eq!((failed.offer, failed.failure.as_deref()), (false, Some("nothing can be drawn")));
    // It came up after all. That it can fail is known.
    files.native_ready("0.2.0").unwrap();
    let ready = state(&files, Ok(()), false);
    assert_eq!((ready.offer, ready.failure), (false, None));
    // Another version may do better.
    assert!(files.state(Interface::Web, Ok(()), false, "0.2.1").offer);
}

#[test]
fn it_is_said_why_native_does_not_open() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    files.choose(Interface::Native).unwrap();
    for (missing, text) in [
        (NotInstalled::Missing, "gitgud-native.exe is missing"),
        (NotInstalled::Damaged, "gitgud-native.exe is damaged"),
        (NotInstalled::OtherVersion("0.1.9".into()), "gitgud-native.exe is of another version (0.1.9)"),
    ] {
        assert_eq!(state(&files, Err(missing), false).failure.as_deref(), Some(text));
    }
    assert_eq!(state(&files, Ok(()), false).failure, None);
}

/// Of a run in this sign-in to Windows, which ends without a word.
fn crashes(files: &Files, stage: Stage) {
    let run = files.begin("0.2.0");
    run.reached(stage);
    drop(run);
}

#[cfg(windows)]
#[test]
fn a_run_that_crashed_is_counted_at_the_next_start() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    let start = || files.decide(None, || true, || false, "0.2.0").reason;
    files.choose(Interface::Native).unwrap();
    for (count, reason) in [(1, Reason::Chosen), (2, Reason::Chosen), (3, Reason::Paused)] {
        crashes(&files, Stage::Ready);
        assert_eq!((start(), files.runs().failures.len()), (reason, count));
        assert_eq!((start(), files.runs().failures.len()), (reason, count), "counted twice");
    }
    assert_eq!(files.runs().failures[0].stage, Stage::Ready);
    let log = std::fs::read_to_string(folder.path().join("logs/problems.log")).unwrap();
    assert!(log.contains("did not end well (Ready): it ended unexpectedly"), "{log}");

    // Also when nothing but the next run of native looks. How it is when that
    // one begins before the old one is gone is tested in `tests/runs.rs`.
    files.choose(Interface::Native).unwrap();
    crashes(&files, Stage::Stable);
    files.begin("0.2.0").end();
    assert_eq!((start(), files.runs().failures.len()), (Reason::Chosen, 1));
}

#[cfg(windows)]
#[test]
fn a_failure_somebody_saw_is_counted_once() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    crashes(&files, Stage::Starting);
    files.native_failed(Stage::Starting, "73", "0.2.0").unwrap();
    assert_eq!(state(&files, Ok(()), false).failure.as_deref(), Some("73"));
    assert_eq!(files.runs().failures.len(), 1);
}

#[test]
fn a_normal_end_is_no_failure() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    for stage in [Stage::Starting, Stage::Ready, Stage::Stable] {
        let run = files.begin("0.2.0");
        run.reached(stage);
        run.end();
    }
    assert_eq!(files.known_runs("0.2.0", alive::sign_in).failures, []);
    let files: Vec<_> = std::fs::read_dir(folder.path()).unwrap().flatten().collect();
    assert!(
        files.len() == 1 && files[0].metadata().unwrap().len() == 0,
        "nothing is written without need: {files:?}"
    );
}

#[test]
fn two_failures_pause_and_a_new_version_ends_that() {
    let folder = tempfile::tempdir().unwrap();
    let files = Files(folder.path().into());
    let seen = |version| {
        let state = files.state(Interface::Web, Ok(()), false, version);
        (state.paused, state.failure)
    };
    files.native_failed(Stage::Starting, "first", "0.2.0").unwrap();
    assert_eq!(seen("0.2.0"), (false, Some("first".into())));
    files.native_failed(Stage::Starting, "second", "0.2.0").unwrap();
    assert_eq!(seen("0.2.0"), (true, Some("second".into())));
    assert_eq!(seen("0.2.1"), (false, None));
}
