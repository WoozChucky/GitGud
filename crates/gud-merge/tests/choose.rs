use std::ops::Range;

use gud_merge::{Edit, Left, Merge, Refused, Side, State, Step, MARKER};
use Side::{Ours, Theirs};

/// Two conflicts between lines that are the same on both sides.
const TWO: &str = "\
top
<<<<<<< HEAD
a1
a2
a3
=======
b1
b2
>>>>>>> feature
between
<<<<<<< HEAD
a4
=======
b4
>>>>>>> feature
end
";

fn two() -> Merge {
    Merge::read(TWO, MARKER).unwrap()
}

/// What is in the place of the first conflict.
fn first(merge: &Merge) -> &str {
    &merge.result()[merge.region(0)]
}

/// Where a text is in the result.
fn at(merge: &Merge, text: &str) -> usize {
    merge.result().find(text).unwrap()
}

/// Types something that goes into the field as it is, and gives what it solves.
fn typed(merge: &mut Merge, range: Range<usize>, with: &str) -> Vec<usize> {
    let typed = merge.typed(range.clone(), with).unwrap();
    assert_eq!(typed.edit, Edit { range, text: with.into() });
    typed.solved
}

#[test]
fn lines_come_in_the_order_they_were_ticked() {
    let mut merge = two();
    assert_eq!(merge.tick(0, Ours, 2..3, true), Edit { range: 4..5, text: "a3\n".into() });
    merge.tick(0, Theirs, 0..1, true);
    merge.tick(0, Ours, 0..1, true);
    assert_eq!(first(&merge), "a3\nb1\na1\n");
    merge.tick(0, Ours, 0..1, true);
    assert_eq!(first(&merge), "a3\nb1\na1\n", "a line comes only once");
    // The whole side has its own order, in the place it had.
    merge.tick(0, Ours, 0..3, true);
    assert_eq!(first(&merge), "a1\na2\na3\nb1\n");
    merge.tick(0, Ours, 1..2, false);
    assert_eq!(first(&merge), "a1\na3\nb1\n");
    let ticked: Vec<_> = merge.side(Ours).iter().map(|row| (row.line, row.text, row.ticked)).collect();
    assert_eq!(ticked[..4], [(1, "top", false), (2, "a1", true), (3, "a2", false), (4, "a3", true)]);
    assert_eq!(merge.side(Theirs)[4].conflict, Some((1, 0)));
}

#[test]
fn both_sides_can_be_taken_and_swapped() {
    let mut merge = two();
    merge.tick(0, Ours, 0..3, true);
    assert_eq!(merge.swap(0), None);
    merge.tick(0, Theirs, 0..2, true);
    assert_eq!(first(&merge), "a1\na2\na3\nb1\nb2\n");
    assert!(merge.swap(0).is_some());
    assert_eq!(first(&merge), "b1\nb2\na1\na2\na3\n");
    assert_eq!(merge.swap(1), None);
}

#[test]
fn taking_nothing_is_a_decision() {
    let mut merge = two();
    merge.take_neither(0);
    assert_eq!((merge.open(), first(&merge), &merge.conflicts()[0].state), (1, "", &State::Neither));
    assert!(merge.file().starts_with("top\nbetween\n<<<<<<<"));
    // To take the last line away again is none.
    merge.tick(0, Ours, 0..1, true);
    merge.tick(0, Ours, 0..1, false);
    assert_eq!((merge.open(), merge.file()), (2, TWO.into()));
    // Nor is to tick no line, or one that is not there.
    merge.tick(0, Ours, 1..1, true);
    merge.tick(0, Ours, 7..9, true);
    merge.tick(9, Ours, 0..1, true);
    assert_eq!((merge.open(), merge.undo().is_some()), (2, true));
}

#[test]
fn the_last_open_conflict_is_counted() {
    let mut merge = two();
    let go = |merge: &Merge, from, step| merge.after(from, step).unwrap();
    assert_eq!((go(&merge, None, Step::Next), go(&merge, None, Step::Previous)), (0, 1));
    assert_eq!((go(&merge, Some(1), Step::Next), go(&merge, Some(0), Step::Previous)), (0, 1));
    merge.tick(0, Ours, 0..1, true);
    // The open ones come first, also when it is the one to go from.
    assert_eq!((merge.open(), go(&merge, Some(1), Step::Next), go(&merge, None, Step::Next)), (1, 1, 1));
    merge.take_all(Theirs);
    assert_eq!(merge.open(), 0);
    assert_eq!((go(&merge, Some(1), Step::Next), go(&merge, Some(0), Step::Next)), (0, 1));
    assert_eq!(merge.file(), "top\na1\nbetween\nb4\nend\n", "what was decided stays");
    assert_eq!(Merge::read("a\n", MARKER).unwrap().after(None, Step::Next), None);
}

#[test]
fn typing_beside_a_conflict_moves_it() {
    let mut merge = two();
    let (top, between) = (at(&merge, "top"), at(&merge, "between"));
    assert_eq!(typed(&mut merge, top..top + 3, "a longer top"), [] as [usize; 0]);
    // In front of the line behind it.
    let between = between + "a longer top".len() - 3;
    assert_eq!(typed(&mut merge, between..between, "in "), [] as [usize; 0]);
    // The whole line before it goes, and the one before that ends as it did.
    assert_eq!(typed(&mut merge, 0..13, ""), [] as [usize; 0]);
    assert_eq!((merge.open(), merge.region(0)), (2, 0..1));
    assert_eq!(merge.file(), TWO.replace("top\n", "").replace("between", "in between"));
}

#[test]
fn typing_in_a_conflict_solves_it() {
    let mut merge = two();
    let start = merge.region(0).start;
    // An empty line is no answer yet, and its place is none for the file.
    assert_eq!(typed(&mut merge, start..start, "\n  "), [] as [usize; 0]);
    assert_eq!((merge.open(), merge.file()), (2, TWO.into()));
    assert_eq!(typed(&mut merge, start..start, "x"), [0]);
    assert_eq!((merge.open(), &merge.conflicts()[0].state), (1, &State::Typed));
    assert_eq!(first(&merge), "x\n  \n");
    // To tick a line replaces what was written, which can be brought back.
    merge.tick(0, Ours, 0..1, true);
    assert_eq!(first(&merge), "a1\n");
    merge.undo();
    assert_eq!(first(&merge), "x\n  \n");
}

#[test]
fn typing_across_two_conflicts_solves_both() {
    let mut merge = two();
    let (start, end) = (at(&merge, "p\n"), merge.region(1).end);
    assert_eq!(typed(&mut merge, start..end, "p\nmine\n"), [0, 1]);
    assert_eq!((merge.open(), merge.file()), (0, "top\nmine\nend\n".into()));
    assert_eq!(first(&merge), "p\nmine\n");
    assert_eq!(merge.region(1), 9..9);
    merge.undo();
    assert_eq!((merge.open(), merge.file()), (2, TWO.into()));
}

/// One key too many must not count as an answer. To decide for nothing there is
/// `take_neither`.
#[test]
fn taking_away_the_empty_line_of_an_open_conflict_does_nothing() {
    let mut merge = two();
    let place = merge.region(0);
    // Delete on its line, and Backspace on the line behind it, are the same.
    assert_eq!(merge.typed(place.clone(), ""), Err(Refused::Open(0)));
    // And so is Backspace on its own line.
    assert_eq!(merge.typed(place.start - 1..place.start, ""), Err(Refused::Open(0)));
    assert_eq!((merge.undo(), merge.open(), merge.file()), (None, 2, TWO.into()));
}

#[test]
fn deleting_text_together_with_a_place_is_an_answer() {
    let mut merge = two();
    let end = merge.region(0).end;
    assert_eq!(typed(&mut merge, 0..end, ""), [0]);
    assert_eq!((&merge.conflicts()[0].state, merge.open()), (&State::Neither, 1));
    assert!(merge.file().starts_with("between\n<<<<<<<"));
}

/// Who deletes the line before it and its end has not said anything about the
/// conflict, which gets that line end back.
#[test]
fn what_is_deleted_before_an_open_conflict_does_not_solve_it() {
    let mut merge = two();
    let start = merge.region(1).start;
    let range = at(&merge, "etween")..start;
    let typed = merge.typed(range.clone(), "").unwrap();
    assert_eq!((typed.edit, typed.solved), (Edit { range: range.clone(), text: "\n".into() }, vec![]));
    assert_eq!((merge.open(), merge.file()), (2, TWO.replace("between", "b")));
    merge.undo();
    let typed = merge.typed(range.clone(), "ig").unwrap();
    assert_eq!((typed.edit, typed.solved), (Edit { range, text: "ig\n".into() }, vec![]));
    assert_eq!((merge.open(), merge.file()), (2, TWO.replace("between", "big")));
}

/// Found in review: the place of the first one was left behind in the middle of
/// a line, and what was taken for it later went in there.
#[test]
fn a_decided_conflict_right_before_another_moves_along() {
    let text = TWO.replace("top\n", "top\nline above\n");
    let start = || {
        let mut merge = Merge::read(&text, MARKER).unwrap();
        merge.take_neither(0);
        merge.tick(1, Ours, 0..1, true);
        let between = at(&merge, "between");
        typed(&mut merge, between..between + 8, "");
        merge
    };
    // Backspace at the start of the second one.
    let mut merge = start();
    let place = merge.region(1).start;
    typed(&mut merge, place - 1..place, "");
    merge.tick(0, Ours, 0..1, true);
    assert!(merge.file().starts_with("top\nline above\na1\na4\nend"), "{}", merge.file());
    // More goes than the place is long.
    let mut merge = start();
    typed(&mut merge, 1..place, "");
    assert_eq!(merge.region(0), 1..1);
    merge.tick(0, Ours, 0..1, true);
    assert_eq!((merge.file(), merge.open()), ("t\na1\na4\nend\n".into(), 0));
}

/// Two names came together in one: a side has a conflict in itself. What is
/// left of it must not go into a commit without a question.
#[test]
fn markers_that_are_left_are_not_nothing() {
    let inner = "<<<<<<<< HEAD:a.txt\nx\n========\ny\n>>>>>>>> side:b.txt\n";
    let text = format!("top\n<<<<<<< HEAD\n{inner}=======\nz\n>>>>>>> side\nend\n");
    let mut merge = Merge::read(&text, MARKER).unwrap();
    assert_eq!(merge.left(), Left::Open(1));
    merge.tick(0, Ours, 0..5, true);
    assert_eq!((merge.open(), merge.left()), (0, Left::Markers { line: 2 }));
    merge.tick(0, Ours, 0..4, false);
    assert_eq!(merge.left(), Left::Markers { line: 2 });
    merge.take_neither(0);
    assert_eq!(merge.left(), Left::Nothing);
    merge.tick(0, Theirs, 0..1, true);
    assert_eq!(merge.left(), Left::Nothing);
    // Written, or never read as one.
    typed(&mut merge, 0..0, "a\n<<<<<<< b\n");
    assert_eq!(merge.left(), Left::Markers { line: 2 });
    for (text, left) in [
        ("a\n=======\n<<<<<< six\n<<<<<<<x\n x <<<<<<< y\n", Left::Nothing),
        ("a\r\n>>>>>>>\r\n", Left::Markers { line: 2 }),
    ] {
        assert_eq!(Merge::read(text, 20).unwrap().left(), left, "{text:?}");
    }
    // Shorter ones of this file.
    assert_eq!(Merge::read("<<<<<< x\n", 5).unwrap().left(), Left::Markers { line: 1 });
}

/// Each conflict on its own made this take minutes. One pass also gives the
/// field a single edit.
#[test]
fn a_side_is_taken_everywhere_at_once() {
    let text: String = (0..8000)
        .map(|n| {
            let common: String =
                (0..16).map(|line| format!("    let value_{n}_{line} = {line};\n")).collect();
            format!("{common}<<<<<<< HEAD\nours {n}\n=======\ntheirs {n}\n>>>>>>> x\n")
        })
        .collect();
    let mut merge = Merge::read(&text, MARKER).unwrap();
    merge.take_neither(3);
    let mut field = merge.result().to_owned();
    let start = std::time::Instant::now();
    let edits = [Some(merge.take_all(Theirs)), merge.undo(), merge.redo()];
    // Some 40 ms here without optimizing. It was 100 s before.
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    for edit in edits.into_iter().flatten() {
        field.replace_range(edit.range, &edit.text);
    }
    assert_eq!((merge.result(), merge.open()), (&*field, 0));
    assert!(field.contains("theirs 7999\n") && !field.contains("theirs 3\n") && !field.contains("\n\n"));
}

#[test]
fn a_conflict_that_was_joined_with_its_neighbours_starts_on_a_line_of_its_own() {
    let mut merge = two();
    merge.tick(0, Ours, 0..1, true);
    let start = merge.region(0).start;
    typed(&mut merge, start - 1..start, "");
    let end = merge.region(0).end;
    typed(&mut merge, end - 1..end, "");
    assert!(merge.file().starts_with("topa1between\n"));
    merge.reopen(0);
    assert_eq!((merge.file(), merge.open()), (TWO.into(), 2));
    merge.take_neither(0);
    assert!(merge.file().starts_with("top\nbetween\n"));
}

#[test]
fn undo_brings_back_ticks_and_text() {
    let mut merge = two();
    merge.tick(0, Ours, 0..3, true);
    let after = merge.region(0).end;
    for (n, letter) in ["o", "n", "e", " ", "t", "w", "o"].iter().enumerate() {
        typed(&mut merge, after + n..after + n, letter);
    }
    let end = merge.region(0).end;
    typed(&mut merge, end - 1..end, "");
    typed(&mut merge, end - 2..end - 1, "");
    assert_eq!((first(&merge), &merge.conflicts()[0].state), ("a1\na2\na", &State::Typed));

    // Word by word. A line end goes alone.
    let mut seen = Vec::new();
    while merge.undo().is_some() {
        seen.push(merge.result()["top\n".len()..].lines().take(4).collect::<Vec<_>>().join("|"));
    }
    let expected =
        ["a1|a2|a3one twobetween|", "a1|a2|a3|one twobetween", "a1|a2|a3|one between", "a1|a2|a3|between"];
    assert_eq!(seen, [&expected[..], &["|between||end"]].concat());
    assert_eq!((merge.file(), merge.open(), merge.undo()), (TWO.into(), 2, None));

    merge.redo();
    assert_eq!(first(&merge), "a1\na2\na3\n");
    assert!(matches!(&merge.conflicts()[0].state, State::Taken { lines } if lines.len() == 3));
    // Something new ends what could be done again.
    merge.take_neither(1);
    assert_eq!(merge.redo(), None);
}

#[test]
fn a_last_line_without_an_end_gets_one_when_text_follows() {
    let read = || {
        let merge = Merge::read("top\n<<<<<<< HEAD\na\n=======\nb\n>>>>>>> x\n", MARKER).unwrap();
        merge.with_last(Some("a"), None)
    };
    let mut merge = read();
    merge.tick(0, Ours, 0..1, true);
    assert_eq!(merge.file(), "top\na");
    let mut merge = read();
    let end = merge.result().len();
    typed(&mut merge, end..end, "more\n");
    merge.tick(0, Ours, 0..1, true);
    assert_eq!(merge.file(), "top\na\nmore\n");
}

#[test]
fn a_text_that_is_not_there_is_refused() {
    let mut merge = Merge::read("é\n", MARKER).unwrap();
    assert_eq!(merge.typed(0..99, "x"), Err(Refused::Outside));
    assert_eq!(merge.typed(1..1, "x"), Err(Refused::Outside));
    assert_eq!((merge.undo(), merge.result()), (None, "é\n"));
}

/// Suggested lines for these conflicts.
fn suggest(merge: &mut Merge, texts: &[(usize, &str)]) -> Edit {
    let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
    merge.suggest(&texts.iter().map(|(at, text)| (*at, lines(text))).collect())
}

const SUGGESTED: State = State::Suggested { is_confirmed: false };

fn states(merge: &Merge) -> Vec<State> {
    merge.conflicts().iter().map(|conflict| conflict.state.clone()).collect()
}

#[test]
fn suggestions_are_undone_together() {
    let mut merge = two();
    typed(&mut merge, 0..0, "typed ");
    let before = merge.result().to_owned();
    suggest(&mut merge, &[(1, "new 2"), (0, "new 1\n  more"), (7, "unknown")]);
    assert_eq!(merge.result(), "typed top\nnew 1\n  more\nbetween\nnew 2\nend\n");
    assert_eq!(states(&merge), [SUGGESTED, SUGGESTED]);
    assert_eq!(merge.left(), Left::Nothing);
    let after = merge.file();
    assert_eq!(after, merge.result());
    merge.undo();
    assert_eq!((merge.result(), merge.open()), (&*before, 2));
    merge.redo();
    assert_eq!((merge.file(), states(&merge)), (after, vec![SUGGESTED, SUGGESTED]));
    merge.undo();
    merge.undo();
    assert_eq!(merge.file(), TWO);
}

#[test]
fn a_suggestion_never_changes_what_is_decided() {
    for decide in [
        |merge: &mut Merge| drop(merge.tick(0, Ours, 1..2, true)),
        |merge: &mut Merge| drop(merge.take_neither(0)),
        |merge: &mut Merge| drop(merge.typed(4..4, "mine").unwrap()),
        |merge: &mut Merge| drop(suggest(merge, &[(0, "the first one")])),
    ] {
        let mut merge = two();
        decide(&mut merge);
        let (text, state) = (first(&merge).to_owned(), states(&merge)[0].clone());
        assert_eq!(suggest(&mut merge, &[(0, "other")]), Edit::default());
        suggest(&mut merge, &[(0, "other"), (1, "new")]);
        assert_eq!((first(&merge), &states(&merge)[0]), (&*text, &state));
        assert_eq!(&merge.result()[merge.region(1)], "new\n");
    }
}

#[test]
fn a_suggestion_stays_one_until_it_is_changed_or_confirmed() {
    let mut merge = two();
    suggest(&mut merge, &[(0, "new"), (1, "")]);
    assert_eq!(merge.result(), "top\nnew\nbetween\nend\n");
    // Beside it, and in it.
    typed(&mut merge, 0..0, "x");
    assert_eq!(states(&merge), [SUGGESTED, SUGGESTED]);
    let at = at(&merge, "new");
    typed(&mut merge, at..at, "a ");
    assert_eq!(states(&merge), [State::Typed, SUGGESTED]);
    merge.undo();
    merge.confirm(0);
    assert_eq!(states(&merge), [State::Suggested { is_confirmed: true }, SUGGESTED]);
    let text = merge.result().to_owned();
    merge.confirm(0);
    merge.undo();
    assert_eq!((states(&merge), merge.result()), (vec![SUGGESTED, SUGGESTED], &*text));
    merge.tick(0, Theirs, 0..2, true);
    assert_eq!(first(&merge), "b1\nb2\n");
    // There is nothing to confirm.
    let done = merge.clone();
    merge.confirm(0);
    merge.confirm(7);
    assert_eq!(states(&merge), states(&done));
}

/// Also those that are decided, as long as nobody has confirmed them.
#[test]
fn the_way_goes_over_suggestions_too() {
    let mut merge = two();
    suggest(&mut merge, &[(0, "new")]);
    assert_eq!(merge.after(Some(1), Step::Next), Some(0));
    assert_eq!(merge.after(Some(0), Step::Next), Some(1));
    merge.confirm(0);
    assert_eq!(merge.after(Some(1), Step::Next), Some(1));
}

#[test]
fn suggested_lines_end_as_the_file_does() {
    // One line of ours ends in its own way.
    let marked = "a\r\n<<<<<<< a\r\n1\r\nx\n=======\r\n2\r\n>>>>>>> b\r\nz\r\n";
    let mut merge = Merge::read(marked, MARKER).unwrap();
    suggest(&mut merge, &[(0, "x\nnew\n1")]);
    assert_eq!(merge.file(), "a\r\nx\nnew\r\n1\r\nz\r\n");
    merge.undo();
    assert_eq!(merge.file(), marked);
}

#[test]
fn a_suggested_last_line_ends_as_that_of_the_sides() {
    let marked = "a\n<<<<<<< a\n1\nours\n=======\ntheirs\n>>>>>>> b\n";
    let of = |ours: Option<&str>, theirs: Option<&str>, text: &str| {
        let mut merge = Merge::read(marked, MARKER).unwrap().with_last(ours, theirs);
        suggest(&mut merge, &[(0, text)]);
        merge.file()
    };
    let (ours, theirs) = (Some("ours"), Some("theirs"));
    assert_eq!(of(ours, theirs, "new\nlast"), "a\nnew\nlast");
    assert_eq!(of(ours, theirs, "ours\n1"), "a\nours\n1");
    assert_eq!(of(None, None, "new"), "a\nnew\n");
    // As in the side it is from; one that is of neither gets an end.
    assert_eq!(of(ours, None, "ours"), "a\nours");
    assert_eq!(of(ours, None, "theirs"), "a\ntheirs\n");
    assert_eq!(of(ours, None, "new"), "a\nnew\n");
    assert_eq!(of(ours, theirs, ""), "a\n");
    // Further up in the file, every line has one.
    let mut merge = Merge::read("<<<<<<< a\n1\n=======\n2\n>>>>>>> b\nend", MARKER).unwrap();
    suggest(&mut merge, &[(0, "new")]);
    assert_eq!(merge.file(), "new\nend");
}

/// Both have added the file, so nothing is around it.
#[test]
fn a_whole_file_can_be_suggested() {
    let marked = "\u{feff}<<<<<<< a\n\u{feff}1\n=======\n\u{feff}2\n>>>>>>> b\n";
    let mut merge = Merge::read(marked, MARKER).unwrap();
    assert_eq!(merge.around(0, 5), (vec![], vec![]));
    suggest(&mut merge, &[(0, "\tnew\n\n")]);
    assert_eq!(merge.file(), "\u{feff}\tnew\n\n");
}

#[test]
fn what_is_around_a_conflict_ends_at_the_next_open_one() {
    let mut merge = two();
    assert_eq!(merge.around(0, 5), (vec!["top"], vec!["between"]));
    assert_eq!(merge.around(1, 5), (vec!["between"], vec!["end"]));
    assert_eq!(merge.around(7, 5), (vec![], vec![]));
    merge.tick(0, Ours, 0..3, true);
    assert_eq!(merge.around(1, 5), (vec!["top", "a1", "a2", "a3", "between"], vec!["end"]));
    assert_eq!(merge.around(1, 2), (vec!["a3", "between"], vec!["end"]));
}
