//! Made-up files, merged by the real Git. Whatever it writes has to be read,
//! and taking one side everywhere has to give what Git gives when it is told to
//! take that side.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use gud_merge::{is_marked, last_without_end, Edit, Merge, Refused, Side, State, Step, MARKER};
use tempfile::TempDir;

const FILES: usize = 1000;

/// The same numbers each time, so that a failure can be looked at again.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end.max(1) as u64) as usize
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

/// Few, so that lines repeat, and some that are nearly markers.
const LINES: &[&str] = &[
    "",
    "}",
    "    }",
    "let a = 1;",
    "let b = 2;",
    "a",
    "b",
    "c",
    "não é 日本 🦀",
    "tab\there",
    "blank behind  ",
    "<<<<<<",
    "<<<<<<<< eight",
    "=======x",
    " =======",
    ">>>>>>>>>>",
    "|||||| six",
    "\r",
];

fn text(lines: &[(String, &str)], has_end: bool, mark: bool) -> String {
    let mut text = String::from(if mark { "\u{feff}" } else { "" });
    for (at, (line, end)) in lines.iter().enumerate() {
        text += line;
        if has_end || at + 1 < lines.len() {
            text += end;
        }
    }
    text
}

fn changed<'a>(random: &mut Random, base: &[(String, &'a str)], ends: &[&'a str]) -> Vec<(String, &'a str)> {
    let mut lines = base.to_vec();
    for _ in 0..random.below(5) {
        let at = random.below(lines.len() + 1);
        let gone = random.below(4).min(lines.len() - at);
        let new = (0..random.below(4)).map(|_| (random.one(LINES).to_owned(), random.one(ends)));
        lines.splice(at..at + gone, new.collect::<Vec<_>>());
    }
    lines
}

/// Base, ours, theirs.
fn versions(random: &mut Random) -> [String; 3] {
    let ends: &[&str] = match random.below(4) {
        0 => &["\r\n"],
        1 => &["\n", "\n", "\r\n"],
        _ => &["\n"],
    };
    let count = random.below(14);
    let base: Vec<_> = (0..count).map(|_| (random.one(LINES).to_owned(), random.one(ends))).collect();
    let (ours, theirs) = (changed(random, &base, ends), changed(random, &base, ends));
    let mark = random.below(8) == 0;
    [base, ours, theirs].map(|lines| {
        let keeps = random.below(6) > 0;
        text(&lines, random.below(4) > 0, mark && keeps)
    })
}

/// Whether it worked, and what Git said.
fn git(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git").args(args).current_dir(dir).env("GIT_EDITOR", ":").output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn done(dir: &Path, args: &[&str]) {
    let (worked, words) = git(dir, args);
    assert!(worked, "git {args:?}: {words}");
}

struct Merged {
    versions: Vec<[String; 3]>,
    /// By style of the markers.
    marked: Vec<(&'static str, Vec<String>)>,
    /// What Git gives when it takes ours everywhere, and theirs.
    sides: [Vec<String>; 2],
}

fn merged() -> &'static Merged {
    static MERGED: OnceLock<Merged> = OnceLock::new();
    MERGED.get_or_init(|| merge(0x5eed_0001))
}

fn merge(seed: u64) -> Merged {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path();
    let mut random = Random(seed);
    let versions: Vec<_> = (0..FILES).map(|_| versions(&mut random)).collect();
    let name = |at: usize| dir.join(format!("{at}.txt"));
    let commit = |version: usize| {
        versions.iter().enumerate().for_each(|(at, of)| std::fs::write(name(at), &of[version]).unwrap());
        done(dir, &["add", "-A"]);
        done(dir, &["commit", "-q", "--allow-empty", "-m", "x"]);
    };
    done(dir, &["init", "-q", "-b", "main"]);
    let config = [
        "user.name=Test",
        "user.email=test@test.invalid",
        "commit.gpgsign=false",
        "core.autocrlf=false",
        "core.safecrlf=false",
        "merge.renames=false",
        // Nothing that tidies up in the background while others read.
        "gc.auto=0",
        "maintenance.auto=false",
    ];
    for (key, value) in config.iter().filter_map(|setting| setting.split_once('=')) {
        done(dir, &["config", key, value]);
    }
    commit(0);
    done(dir, &["checkout", "-q", "-b", "side"]);
    commit(2);
    done(dir, &["checkout", "-q", "main"]);
    commit(1);

    // All at once, as a thousand files take a while. Each is a copy that writes
    // its own objects: on Windows, Git fails with "Permission denied" when two
    // write the same one at the same moment.
    let merge = |name: &'static str, args: &'static [&'static str], stops: bool| {
        let folder = dir.join("trees").join(name);
        let (from, to) = (dir.to_string_lossy().into_owned(), folder.to_string_lossy().into_owned());
        let merge = move || {
            let config = config.iter().flat_map(|setting| ["-c", setting]);
            let clone = ["clone", "-q", "--shared", "-b", "main"].into_iter().chain(config);
            done(Path::new(&from), &clone.chain([&*from, &*to]).collect::<Vec<_>>());
            done(&folder, &["branch", "-q", "side", "origin/side"]);
            let (worked, words) = git(&folder, args);
            assert!(worked != stops && !words.contains("error:"), "git {args:?}: {words}");
            let read = |at| std::fs::read_to_string(folder.join(format!("{at}.txt"))).unwrap();
            (0..FILES).map(read).collect::<Vec<_>>()
        };
        std::thread::spawn(merge)
    };
    let marked = [
        ("merge", merge("a", &["-c", "merge.conflictStyle=merge", "merge", "side"], true)),
        ("diff3", merge("b", &["-c", "merge.conflictStyle=diff3", "merge", "side"], true)),
        ("zdiff3", merge("c", &["-c", "merge.conflictStyle=zdiff3", "merge", "side"], true)),
    ];
    let sides = [
        merge("d", &["merge", "-q", "--no-commit", "-X", "ours", "side"], false),
        merge("e", &["merge", "-q", "--no-commit", "-X", "theirs", "side"], false),
    ];
    let marked = marked.map(|(style, files)| (style, files.join().unwrap()));
    let sides = sides.map(|files| files.join().unwrap());
    Merged { versions, marked: marked.into(), sides }
}

fn read(marked: &str, [_, ours, theirs]: &[String; 3]) -> Merge {
    assert!(!is_marked(ours, MARKER) && !is_marked(theirs, MARKER));
    Merge::read(marked, MARKER).unwrap().with_last(last_without_end(ours), last_without_end(theirs))
}

fn apply(field: &mut String, edit: &Edit) {
    field.replace_range(edit.range.clone(), &edit.text);
}

fn check(merge: &Merge, field: &str) {
    assert_eq!(merge.result(), field, "the field shows something else");
    let mut from = 0;
    for (at, conflict) in merge.conflicts().iter().enumerate() {
        let region = merge.region(at);
        assert!(from <= region.start && region.end <= field.len(), "{region:?} after {from}");
        let text = &field[region.clone()];
        match &conflict.state {
            State::Open => {
                assert!(!text.is_empty() && text.trim().is_empty(), "{text:?} is open");
            }
            State::Neither => assert_eq!(text, ""),
            State::Taken { lines } => {
                assert!(region.start == 0 || field[..region.start].ends_with('\n'));
                let lines: Vec<_> =
                    lines.iter().map(|(side, line)| &*conflict.side(*side)[*line as usize].text).collect();
                let lines = lines.join("\n");
                // A last line without an end can be empty: in a file that is only a mark.
                assert!(text == lines || text.strip_suffix('\n') == Some(&*lines), "{text:?} {conflict:?}");
            }
            State::Typed | State::Suggested { .. } => {}
        }
        from = region.end;
    }
    let open = merge.conflicts().iter().filter(|conflict| conflict.state == State::Open).count();
    assert_eq!(merge.open(), open);
    let next = merge.after(None, Step::Next);
    assert_eq!(next.is_some(), !merge.conflicts().is_empty());
    let is_unsettled =
        |state: &State| matches!(state, State::Open | State::Suggested { is_confirmed: false });
    let any = merge.conflicts().iter().any(|conflict| is_unsettled(&conflict.state));
    assert!(!any || next.is_some_and(|at| is_unsettled(&merge.conflicts()[at].state)));
}

/// What is left to solve reads the same when the file is opened again.
fn check_file(merge: &Merge, of: &[String; 3]) {
    if is_marked(merge.result(), MARKER) {
        return; // a marker was typed
    }
    let again = read(&merge.file(), of);
    let left = |merge: &Merge| {
        let open = merge.conflicts().iter().filter(|conflict| conflict.state == State::Open);
        let texts = |side: &[gud_merge::Line]| {
            // A lone `\r` at the end belongs to the line end once text follows it.
            side.iter().map(|line| line.text.trim_end_matches('\r').to_owned()).collect::<Vec<_>>()
        };
        open.map(|of| [texts(&of.ours), texts(&of.theirs)]).collect::<Vec<_>>()
    };
    assert_eq!(left(&again), left(merge));
    assert_eq!(again.open(), again.conflicts().len());
    assert_eq!(again.file(), merge.file());
}

#[test]
fn a_side_taken_everywhere_is_what_git_gives() {
    let all = merged();
    for (style, files) in &all.marked {
        let mut conflicts = 0;
        for (at, marked) in files.iter().enumerate() {
            let merge = read(marked, &all.versions[at]);
            assert_eq!(merge.file(), *marked, "{style} {at}: nothing was chosen");
            conflicts += usize::from(merge.open() > 0);
            for (side, expected) in [Side::Ours, Side::Theirs].into_iter().zip(&all.sides) {
                let mut merge = merge.clone();
                merge.take_all(side);
                assert_eq!(merge.open(), 0);
                assert_eq!(merge.file(), expected[at], "{style} {at} {side:?}: {marked:?}");
                // What is shown beside the result is the same.
                let rows = merge.side(side);
                let shown: Vec<_> = rows.iter().map(|row| row.text).collect();
                let bare = |line: &'static str| {
                    let line = line.trim_start_matches('\u{feff}');
                    line.strip_suffix("\r\n").or(line.strip_suffix('\n')).unwrap_or(line)
                };
                if expected[at] != "\u{feff}" {
                    assert_eq!(shown, expected[at].split_inclusive('\n').map(bare).collect::<Vec<_>>());
                }
                assert!(rows.iter().all(|row| row.ticked == row.conflict.is_some()));
            }
        }
        assert!(conflicts > FILES / 3, "{style}: only {conflicts} files have conflicts");
    }
}

#[test]
fn whatever_is_done_can_be_undone_and_saved() {
    let all = merged();
    let mut random = Random(0x5eed_0003);
    for (style, files) in &all.marked {
        for (at, marked) in files.iter().enumerate() {
            let start = read(marked, &all.versions[at]);
            let count = start.conflicts().len();
            if count == 0 {
                continue;
            }
            for types in [false, true] {
                let (mut merge, mut field) = (start.clone(), start.result().to_owned());
                let mut texts = vec![field.clone()];
                for _ in 0..random.below(25) {
                    let conflict = random.below(count);
                    let side = if random.below(2) == 0 { Side::Ours } else { Side::Theirs };
                    let lines = merge.conflicts()[conflict].side(side).len() as u32;
                    let edit = match random.below(if types { 14 } else { 9 }) {
                        0 => merge.tick(conflict, side, 0..lines, true),
                        1 | 2 => {
                            let from = random.below(lines as usize + 1) as u32;
                            let to = from + random.below(3) as u32;
                            merge.tick(conflict, side, from..to, random.below(3) > 0)
                        }
                        3 => merge.take_neither(conflict),
                        4 => merge.swap(conflict).unwrap_or_default(),
                        5 => merge.reopen(conflict),
                        6 if random.below(5) == 0 => merge.take_all(side),
                        6 => merge.undo().unwrap_or_default(),
                        7 => {
                            let mut texts = HashMap::new();
                            for at in 0..count {
                                if random.below(3) > 0 {
                                    let some = ["", "}", "let a = 1;", "não é 日本 🦀", "\tnew  "];
                                    let lines = (0..random.below(4)).map(|_| random.one(&some).to_owned());
                                    texts.insert(at, lines.collect());
                                }
                            }
                            merge.suggest(&texts)
                        }
                        8 => {
                            merge.confirm(conflict);
                            Edit::default()
                        }
                        _ => {
                            let spot = |random: &mut Random| {
                                let mut at = random.below(field.len() + 1);
                                while !field.is_char_boundary(at) {
                                    at -= 1;
                                }
                                at
                            };
                            let from = spot(&mut random);
                            // Mostly at one place or one character, like somebody who types.
                            let next = field[from..].chars().next().map_or(0, char::len_utf8);
                            let to = match random.below(4) {
                                0 => from.max(spot(&mut random)),
                                1 => from + next,
                                _ => from,
                            };
                            let with =
                                random.one(&["x", "ü", "\n", " ", "", "one\ntwo", "p\r\nq\n", "end\n"]);
                            match merge.typed(from..to, with) {
                                Ok(typed) => typed.edit,
                                Err(Refused::Open(_)) => Edit::default(),
                                Err(Refused::Outside) => panic!("{from}..{to} is in {field:?}"),
                            }
                        }
                    };
                    apply(&mut field, &edit);
                    check(&merge, &field);
                    check_file(&merge, &all.versions[at]);
                    texts.push(field.clone());
                }
                let (end, file) = (merge.conflicts().to_vec(), merge.file());
                let mut steps = 0;
                while let Some(edit) = merge.undo() {
                    apply(&mut field, &edit);
                    check(&merge, &field);
                    assert!(texts.contains(&field), "{style} {at}: {field:?} was never there");
                    steps += 1;
                }
                assert_eq!(field, start.result());
                assert_eq!(merge.file(), *marked);
                assert_eq!(merge.conflicts(), start.conflicts());
                for _ in 0..steps {
                    let edit = merge.redo().unwrap();
                    apply(&mut field, &edit);
                    check(&merge, &field);
                }
                assert_eq!((merge.conflicts(), merge.file()), (&end[..], file));
            }
        }
    }
}
