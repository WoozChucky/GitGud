use gud_merge::{Edit, Merge, Outside, Side, State, Step, MARKER};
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
    assert_eq!(merge.typed(top..top + 3, "a longer top"), Ok(vec![]));
    // In front of the line behind it.
    let between = between + "a longer top".len() - 3;
    assert_eq!(merge.typed(between..between, "in "), Ok(vec![]));
    // The whole line before it goes, and the one before that ends as it did.
    assert_eq!(merge.typed(0..13, ""), Ok(vec![]));
    assert_eq!((merge.open(), merge.region(0)), (2, 0..1));
    assert_eq!(merge.file(), TWO.replace("top\n", "").replace("between", "in between"));
}

#[test]
fn typing_in_a_conflict_solves_it() {
    let mut merge = two();
    let start = merge.region(0).start;
    // An empty line is no answer yet, and its place is none for the file.
    assert_eq!(merge.typed(start..start, "\n  "), Ok(vec![]));
    assert_eq!((merge.open(), merge.file()), (2, TWO.into()));
    assert_eq!(merge.typed(start..start, "x"), Ok(vec![0]));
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
    assert_eq!(merge.typed(start..end, "p\nmine\n"), Ok(vec![0, 1]));
    assert_eq!((merge.open(), merge.file()), (0, "top\nmine\nend\n".into()));
    assert_eq!(first(&merge), "p\nmine\n");
    assert_eq!(merge.region(1), 9..9);
    merge.undo();
    assert_eq!((merge.open(), merge.file()), (2, TWO.into()));
}

#[test]
fn deleting_a_place_by_hand_does_not_leave_it_open() {
    let mut merge = two();
    // Delete on its line, and Backspace on the line behind it, are the same.
    let place = merge.region(0);
    assert_eq!(merge.typed(place, ""), Ok(vec![0]));
    // Backspace on its own line joins it with the one before.
    let place = merge.region(1);
    assert_eq!(merge.typed(place.start - 1..place.start, ""), Ok(vec![1]));
    assert!(merge.conflicts().iter().all(|conflict| conflict.state == State::Neither));
    assert_eq!(merge.file(), "top\nbetween\nend\n");
}

#[test]
fn a_conflict_that_was_joined_with_its_neighbours_starts_on_a_line_of_its_own() {
    let mut merge = two();
    merge.tick(0, Ours, 0..1, true);
    let start = merge.region(0).start;
    merge.typed(start - 1..start, "").unwrap();
    let end = merge.region(0).end;
    merge.typed(end - 1..end, "").unwrap();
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
        merge.typed(after + n..after + n, letter).unwrap();
    }
    let end = merge.region(0).end;
    merge.typed(end - 1..end, "").unwrap();
    merge.typed(end - 2..end - 1, "").unwrap();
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
fn a_text_that_is_not_there_is_refused() {
    let mut merge = Merge::read("é\n", MARKER).unwrap();
    assert_eq!(merge.typed(0..99, "x"), Err(Outside));
    assert_eq!(merge.typed(1..1, "x"), Err(Outside));
    assert_eq!((merge.undo(), merge.result()), (None, "é\n"));
}
