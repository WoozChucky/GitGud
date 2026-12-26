use gud_merge::{
    is_marked, last_without_end, marker_size, marker_size_in, End, Merge, Side, State, Unreadable, MARKER,
};

const PLAIN: &str = "top\n<<<<<<< HEAD\nmine\n=======\nyours\n>>>>>>> feature\nend\n";

fn read(marked: &str) -> Merge {
    Merge::read(marked, MARKER).unwrap()
}

fn texts(merge: &Merge, side: Side) -> Vec<&str> {
    merge.conflicts()[0].side(side).iter().map(|line| &*line.text).collect()
}

#[test]
fn all_three_styles_of_markers_are_read() {
    let base = |merge: &Merge| {
        let base = merge.conflicts()[0].base.as_ref()?;
        Some(base.iter().map(|line| line.text.clone()).collect::<Vec<_>>())
    };
    let merge = read(PLAIN);
    assert_eq!((texts(&merge, Side::Ours), texts(&merge, Side::Theirs)), (vec!["mine"], vec!["yours"]));
    assert_eq!((base(&merge), merge.open()), (None, 1));

    // diff3 and zdiff3 look alike.
    let old = PLAIN.replace("=======\n", "||||||| 1a2b3c4\nold\n=======\n");
    let merge = read(&old);
    assert_eq!((texts(&merge, Side::Ours), texts(&merge, Side::Theirs)), (vec!["mine"], vec!["yours"]));
    assert_eq!(base(&merge), Some(vec!["old".to_string()]));
    // Both sides have added something where there was nothing.
    let merge = read(&PLAIN.replace("=======\n", "||||||| 1a2b3c4\n=======\n"));
    assert_eq!(base(&merge), Some(vec![]));
}

#[test]
fn broken_and_nested_markers_are_refused() {
    use Unreadable::{Broken, Nested};
    let cut = |line: &str| Merge::read(&PLAIN.replacen(line, "", 1), MARKER).unwrap_err();
    assert_eq!(cut("<<<<<<< HEAD\n"), Broken { line: 3 });
    assert_eq!(cut("=======\n"), Broken { line: 5 });
    assert_eq!(cut(">>>>>>> feature\n"), Broken { line: 6 });
    assert_eq!(cut("<<<<<<< HEAD\nmine\n=======\nyours\n"), Broken { line: 2 });
    for (more, line) in [("=======\n", 5), ("||||||| x\n", 5), ("<<<<<<< x\n", 5)] {
        let twice = PLAIN.replace("=======\n", &format!("=======\n{more}"));
        let expected = if more.starts_with('<') { Nested { line } } else { Broken { line } };
        assert_eq!(Merge::read(&twice, MARKER).unwrap_err(), expected);
    }
    let nested = PLAIN.replace("mine\n", PLAIN);
    assert_eq!(Merge::read(&nested, MARKER).unwrap_err(), Nested { line: 4 });
    // Of a marker that was forgotten while solving by hand, too.
    assert_eq!(Merge::read("a\n=======\nb\n", MARKER).unwrap_err(), Broken { line: 2 });
}

/// It is invisible, and only at the very start of a file it means something.
#[test]
fn a_mark_in_the_middle_of_a_file_stays_there() {
    let marked = PLAIN.replace("mine", "\u{feff}mine").replace("yours", "\u{feff}yours");
    for (side, own) in [(Side::Ours, "mine"), (Side::Theirs, "yours")] {
        let mut merge = read(&marked);
        merge.take_all(side);
        assert_eq!(merge.file(), format!("top\n\u{feff}{own}\nend\n"));
    }
    // The last line of it, too, when nothing ends that.
    let marked = marked.replace("end\n", "");
    let version = |own: &str| format!("top\n\u{feff}{own}");
    let (ours, theirs) = (version("mine"), version("yours"));
    let mut merge = read(&marked).with_last(last_without_end(&ours), last_without_end(&theirs));
    merge.take_all(Side::Theirs);
    assert_eq!(merge.file(), theirs);
    // At the start of the file it is the mark of the file.
    let mut merge = read(&marked.replace("top\n", ""));
    merge.take_all(Side::Ours);
    assert_eq!(merge.file(), "\u{feff}mine\n");
}

/// Somebody writes a headline while another conflict is open. What was saved has
/// to be readable again, with that conflict and with the headline as text.
#[test]
fn what_looks_like_a_marker_beside_an_open_conflict_can_be_read_again() {
    for typed in
        ["Title\n=======\n", "<<<<<<< a\n", "<<<<<<<<<< a\n1\n==========\n2\n>>>>>>>>>> b\n", "||||||| x\r\n"]
    {
        let mut merge = read(PLAIN);
        merge.typed(0..0, typed).unwrap();
        let file = merge.file();
        assert!(file.starts_with(typed), "{file}");
        let size = marker_size_in(&file, &[], MARKER);
        assert!(size > MARKER);
        let again = Merge::read(&file, size).unwrap();
        assert_eq!((again.conflicts(), again.file()), (merge.conflicts(), file));
        // Longer than those of Git only as long as it has to be.
        merge.undo().unwrap();
        assert_eq!(merge.file(), PLAIN);
    }
}

/// Long markers in a version are text, whatever they look like.
#[test]
fn long_markers_that_a_version_has_are_not_those_of_git() {
    let example = "<<<<<<<<< a\n1\n=========\n2\n>>>>>>>>> b\n";
    let file = format!("{example}{PLAIN}");
    let version = |own: &str| format!("{example}top\n{own}\nend\n");
    let versions = [version("mine"), version("yours")];
    let versions = versions.each_ref().map(|version| &**version);
    assert_eq!(marker_size_in(&file, &versions, MARKER), MARKER);
    assert_eq!(marker_size_in(PLAIN, &versions, MARKER), MARKER);
    // Something that nothing ends is none either.
    assert_eq!(marker_size_in(&format!("<<<<<<<<< a\n{PLAIN}"), &[], MARKER), MARKER);
}

#[test]
fn a_file_that_talks_about_markers_is_not_a_conflict() {
    for text in ["", "a\n", " <<<<<<< HEAD\n", "a <<<<<<< b\n", "<<<<<<\n", "<<<<<<<< HEAD\n", "=======x\n"] {
        assert!(!is_marked(text, MARKER), "{text:?}");
        assert_eq!(read(text).conflicts(), [], "{text:?}");
        assert_eq!(read(text).file(), text);
    }
    // Lines like Git's need longer markers.
    let ours = "Merging\n=======\n\n<<<<<<< HEAD\n";
    assert!(is_marked(ours, MARKER) && is_marked("\u{feff}=======\r\n", MARKER));
    assert_eq!(marker_size(&["a\n", "==========\n"], MARKER), 7);
    assert_eq!(marker_size(&["a\n", ours, "==========\n"], MARKER), 11);
    let size = marker_size(&[ours, "b\n"], MARKER);
    let marked = format!("<<<<<<<< a\n{ours}========\nb\n>>>>>>>> b\n");
    let mut merge = Merge::read(&marked, size).unwrap();
    assert_eq!(merge.open(), 1);
    merge.take_all(Side::Ours);
    assert_eq!(merge.file(), ours);
}

#[test]
fn an_empty_side() {
    let mut merge = read("a\n<<<<<<< HEAD\n=======\nyours\n>>>>>>> feature\nb\n");
    assert_eq!(texts(&merge, Side::Ours), [""; 0]);
    merge.take_all(Side::Ours);
    assert_eq!((merge.file(), merge.open()), ("a\nb\n".into(), 0));
    assert_eq!(merge.conflicts()[0].state, State::Neither);
    merge.tick(0, Side::Theirs, 0..1, true);
    // It adds nothing to what is there.
    assert_eq!(merge.tick(0, Side::Ours, 0..0, true), Default::default());
    assert_eq!(merge.file(), "a\nyours\nb\n");
}

#[test]
fn the_last_line_without_an_end() {
    // Git has put line ends into the conflict that the versions do not have.
    let marked = "a\n<<<<<<< HEAD\nmine\n=======\nyours\n>>>>>>> feature\n";
    let start = read(marked).with_last(last_without_end("a\nmine"), last_without_end("a\nyours\n"));
    assert_eq!(start.conflicts()[0].ours[0].end, End::None);
    assert_eq!(start.file(), marked);
    let solved = |solve: &dyn Fn(&mut Merge)| {
        let mut merge = start.clone();
        solve(&mut merge);
        merge.file()
    };
    assert_eq!(solved(&|merge| drop(merge.take_all(Side::Ours))), "a\nmine");
    assert_eq!(solved(&|merge| drop(merge.take_all(Side::Theirs))), "a\nyours\n");
    let both = |merge: &mut Merge, first, second| {
        merge.tick(0, first, 0..1, true);
        merge.tick(0, second, 0..1, true);
    };
    assert_eq!(solved(&|merge| both(merge, Side::Ours, Side::Theirs)), "a\nmine\nyours\n");
    assert_eq!(solved(&|merge| both(merge, Side::Theirs, Side::Ours)), "a\nyours\nmine");
    // Something was written behind it.
    let behind = solved(&|merge| {
        let end = merge.result().len();
        merge.typed(end..end, "more").unwrap();
        merge.take_all(Side::Ours);
    });
    assert_eq!(behind, "a\nmine\nmore");
    // It is only about the end of the file.
    let merge = read(PLAIN).with_last(Some("mine"), None);
    assert_eq!(merge.conflicts()[0].ours[0].end, End::Lf);
}

#[test]
fn line_ends_and_the_mark_stay_as_they_are() {
    // Mixed on purpose: nobody asked to change a line outside of the conflict.
    let marked = "\u{feff}a\r\nb\nc\r\n<<<<<<< HEAD\r\nmine\r\n=======\r\nyours\n>>>>>>> x\r\nd\r\ne\n";
    let mut merge = read(marked);
    assert_eq!(merge.result(), "a\nb\nc\n\nd\ne\n");
    assert_eq!(merge.file(), marked);
    merge.tick(0, Side::Theirs, 0..1, true);
    merge.tick(0, Side::Ours, 0..1, true);
    // A new line ends like most of them, a pasted one is not doubled.
    merge.typed(0..0, "new\npasted\r\n").unwrap();
    assert_eq!(merge.file(), "\u{feff}new\r\npasted\r\na\r\nb\nc\r\nyours\nmine\r\nd\r\ne\n");
    let rows = merge.side(Side::Ours);
    assert_eq!(rows.iter().map(|row| row.text).collect::<Vec<_>>(), ["a", "b", "c", "mine", "d", "e"]);

    // In the first line, a mark is between the markers, and only once in the result.
    let marked = "<<<<<<< HEAD\n\u{feff}mine\n=======\n\u{feff}yours\n>>>>>>> x\nend\n";
    let mut merge = read(marked);
    assert_eq!(merge.file(), marked);
    merge.tick(0, Side::Theirs, 0..1, true);
    merge.tick(0, Side::Ours, 0..1, true);
    assert_eq!(merge.file(), "\u{feff}yours\nmine\nend\n");
    let mut merge = read(&marked.replace("\u{feff}yours", "mine"));
    assert!(merge.conflicts()[0].looks_the_same());
    merge.take_all(Side::Theirs);
    assert_eq!(merge.file(), "mine\nend\n");
    // Text that is written above does not leave the mark in the middle of the file.
    let mut merge = read(marked);
    merge.take_all(Side::Theirs);
    merge.typed(0..0, "above\n").unwrap();
    assert_eq!(merge.file(), "\u{feff}above\nyours\nend\n");
    // Only where another program has written there, everything is where it was.
    let mut merge = read(&format!("above\n{marked}"));
    merge.take_all(Side::Theirs);
    assert_eq!(merge.file(), "above\n\u{feff}yours\nend\n");
    // Nor are there two when another program has put one in front.
    let twice = format!("\u{feff}{marked}");
    let mut merge = read(&twice);
    assert_eq!(merge.file(), twice);
    merge.take_all(Side::Ours);
    assert_eq!(merge.file(), "\u{feff}mine\nend\n");
}

#[test]
fn a_mark_in_front_of_a_marker_is_no_line() {
    let marked = "\u{feff}<<<<<<< HEAD\r\nmine\r\n=======\r\nyours\r\n>>>>>>> x\r\n";
    let mut merge = read(marked);
    assert_eq!(merge.file(), marked);
    merge.take_all(Side::Ours);
    assert_eq!(merge.file(), "\u{feff}mine\r\n");
    let mut merge = read(&marked.replace('\u{feff}', "\u{feff}above\r\n"));
    merge.typed(0..6, "").unwrap();
    assert_eq!(merge.file(), marked);
}

#[test]
fn what_was_solved_by_hand_before_is_text() {
    let half = PLAIN.replace("top\n", "solved by hand\n");
    let merge = read(&format!("{half}{PLAIN}"));
    assert_eq!(merge.open(), 2);
    assert_eq!(merge.result(), "solved by hand\n\nend\ntop\n\nend\n");
    assert_eq!(merge.side(Side::Theirs)[0].text, "solved by hand");
}

#[test]
fn half_done_work_can_be_opened_again() {
    let mut merge = read(&PLAIN.repeat(3));
    merge.tick(1, Side::Ours, 0..1, true);
    let file = merge.file();
    assert_eq!(file, format!("{PLAIN}top\nmine\nend\n{PLAIN}"));
    let again = read(&file);
    assert_eq!((again.open(), again.result()), (2, merge.result()));
}
