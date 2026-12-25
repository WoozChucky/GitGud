//! The cases of `app/ui/features/trackers/trackers.test.tsx` that are about
//! what is decided there.

use gud_ui_core::trackers::{Progress, Query, State};

#[test]
fn what_is_typed_counts_without_blanks_around_it() {
    let mut query = Query::new("");
    assert_eq!((query.mine, query.state, query.project(), query.text()), (true, State::Open, None, None));
    query.take_typed(" GUD ", "  ");
    assert_eq!((query.project().as_deref(), query.text()), (Some("GUD"), None));
}

#[test]
fn a_board_that_is_gone_gives_way_to_the_first() {
    let boards = ["b1", "b2"];
    assert_eq!(Query::new("b2").board_of(boards), Some("b2"));
    assert_eq!(Query::new("deleted").board_of(boards), Some("b1"));
    assert_eq!(Query::new("").board_of(boards), Some("b1"));
    assert_eq!(Query::new("b2").board_of([]), None);
}

#[test]
fn both_trackers_have_words_for_what_is_new() {
    let of = |category| Progress::of(category);
    assert_eq!(
        [of("new"), of("open"), of("indeterminate"), of("done"), of("")],
        [Progress::New, Progress::New, Progress::Started, Progress::Done, Progress::Unknown,]
    );
}
