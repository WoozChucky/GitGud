//! Solving the conflicts of a file.

mod common;

use std::time::{Duration, Instant};

use common::Ui;
use gitgud_native::merge::solving::{language, Solving};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    div, prelude::*, App, Context, Entity, EntityInputHandler as _, FocusHandle, Focusable, Render,
    TestAppContext, Window,
};
use gud_merge::{Merge, Side, State, Step, MARKER};

// ---- the field with the result ----

struct Alone(Entity<Solving>);

impl Focusable for Alone {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).field().focus_handle(cx)
    }
}

impl Render for Alone {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.read(cx).field().clone())
    }
}

fn open<'a>(cx: &'a mut TestAppContext, path: &str, marked: &str) -> (Ui<'a>, Entity<Solving>) {
    let merge = Merge::read(marked, MARKER).unwrap();
    let language = language(path, marked);
    let (mut ui, view) =
        Ui::open(cx, |window, cx| Alone(cx.new(|cx| Solving::new(merge, "Result", language, window, cx))));
    let solving = view.read_with(ui.cx, |view, _| view.0.clone());
    let focus = view.read_with(ui.cx, |view, cx| view.focus_handle(cx));
    ui.with(|window, cx| focus.focus(window, cx));
    (ui, solving)
}

/// What the field shows, which always has to be what the merge says.
fn result(ui: &mut Ui, solving: &Entity<Solving>) -> String {
    solving.read_with(ui.cx, |solving, cx| {
        let shown = solving.field().read(cx).text(cx);
        assert_eq!(shown, solving.merge().result());
        shown
    })
}

fn states(ui: &mut Ui, solving: &Entity<Solving>) -> Vec<State> {
    let conflicts = |solving: &Solving, _: &App| {
        solving.merge().conflicts().iter().map(|conflict| conflict.state.clone()).collect()
    };
    solving.read_with(ui.cx, conflicts)
}

fn pick(ui: &mut Ui, solving: &Entity<Solving>, conflict: usize, side: Side, lines: std::ops::Range<u32>) {
    ui.with(|window, cx| {
        solving.update(cx, |solving, cx| {
            solving.pick(conflict, window, cx, |merge| {
                merge.tick(conflict, side, lines, true);
            });
        });
    });
}

fn caret(ui: &mut Ui, solving: &Entity<Solving>, at: usize) {
    ui.with(|_, cx| {
        let state = solving.read(cx).field().read(cx).state().clone();
        state.update(cx, |state, cx| state.set_selected_range(at..at, cx));
    });
}

const TWO: &str = "one\n<<<<<<< main\nours 1\nours 2\n=======\ntheirs 1\n>>>>>>> other\ntwo\n\
                   <<<<<<< main\nleft\n=======\nright\n>>>>>>> other\nthree\n";

#[gpui_kit::test]
fn picks_and_typing_are_undone_in_order(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");
    pick(&mut ui, &solving, 0, Side::Ours, 0..1);
    pick(&mut ui, &solving, 0, Side::Theirs, 0..1);
    assert_eq!(result(&mut ui, &solving), "one\nours 1\ntheirs 1\ntwo\n\nthree\n");
    // Between the two conflicts.
    caret(&mut ui, &solving, "one\nours 1\ntheirs 1\ntwo".len());
    ui.write("fold");
    ui.write("ed");
    pick(&mut ui, &solving, 1, Side::Theirs, 0..1);
    let all = "one\nours 1\ntheirs 1\ntwofolded\nright\nthree\n";
    assert_eq!(result(&mut ui, &solving), all);

    let texts = [
        "one\nours 1\ntheirs 1\ntwofolded\n\nthree\n",
        "one\nours 1\ntheirs 1\ntwo\n\nthree\n",
        "one\nours 1\ntwo\n\nthree\n",
        "one\n\ntwo\n\nthree\n",
    ];
    for text in texts {
        ui.press("ctrl-z");
        assert_eq!(result(&mut ui, &solving), text);
    }
    assert!(states(&mut ui, &solving).iter().all(|state| *state == State::Open));
    ui.press("ctrl-z");
    assert_eq!(result(&mut ui, &solving), texts[3], "there is nothing before that");
    for text in [texts[2], texts[1], texts[0], all] {
        ui.press("ctrl-y");
        assert_eq!(result(&mut ui, &solving), text);
    }
}

/// The merge decides what a key does, and the field follows it.
#[gpui_kit::test]
fn one_key_too_many_is_no_decision(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    caret(&mut ui, &solving, "one\n".len());
    ui.press("delete");
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");
    // The line above loses its end, and the conflict stays on its own line.
    ui.press("backspace");
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");
    ui.press("ctrl-a");
    ui.press("backspace");
    assert_eq!(result(&mut ui, &solving), "");
    assert_eq!(states(&mut ui, &solving), [State::Neither, State::Neither]);
    ui.press("ctrl-z");
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
}

#[gpui_kit::test]
fn typing_in_a_conflict_solves_it(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    caret(&mut ui, &solving, "one\n".len());
    ui.write("mine");
    ui.press("enter");
    ui.write("too");
    assert_eq!(result(&mut ui, &solving), "one\nmine\ntoo\ntwo\n\nthree\n");
    assert_eq!(states(&mut ui, &solving), [State::Typed, State::Open]);
    let file = ui.with(|window, cx| solving.update(cx, |solving, cx| solving.file(window, cx)));
    let rest = TWO.find("two\n").unwrap();
    assert_eq!(file, format!("one\nmine\ntoo\n{}", &TWO[rest..]));
}

/// The kit tells of keys that come together one after the other, when the field
/// has all of them already.
#[gpui_kit::test]
fn quick_keys_are_neither_lost_nor_mixed_up(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    // In the line above the first conflict, which the merge puts right.
    ui.with(|window, cx| {
        let state = solving.read(cx).field().read(cx).state().clone();
        state.update(cx, |state, cx| {
            state.set_selected_range(3..4, cx);
            state.replace_text_in_range(None, "x", window, cx);
            state.replace_text_in_range(None, "yz", window, cx);
        });
    });
    assert_eq!(result(&mut ui, &solving), "onexyz\n\ntwo\n\nthree\n");
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
    ui.write("!");
    assert_eq!(result(&mut ui, &solving), "onexyz!\n\ntwo\n\nthree\n");
}

/// As with Chinese: until it is done, it is nothing that was written.
#[gpui_kit::test]
fn composing_a_character_does_not_solve_anything(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    let compose = |ui: &mut Ui, text: &str, is_done: bool| {
        ui.with(|window, cx| {
            let state = solving.read(cx).field().read(cx).state().clone();
            state.update(cx, |state, cx| match is_done {
                true => state.replace_text_in_range(None, text, window, cx),
                false => state.replace_and_mark_text_in_range(None, text, None, window, cx),
            });
        });
    };
    caret(&mut ui, &solving, "one\n".len());
    compose(&mut ui, "n", false);
    compose(&mut ui, "ni", false);
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
    // Given up.
    compose(&mut ui, "", false);
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);
    assert_eq!(result(&mut ui, &solving), "one\n\ntwo\n\nthree\n");

    // The other conflict stays open, although the kit tells of the whole text.
    compose(&mut ui, "ni", false);
    compose(&mut ui, "你", true);
    assert_eq!(result(&mut ui, &solving), "one\n你\ntwo\n\nthree\n");
    assert_eq!(states(&mut ui, &solving), [State::Typed, State::Open]);
    ui.press("ctrl-z");
    assert_eq!(states(&mut ui, &solving), [State::Open, State::Open]);

    // What is on its way when a line is taken is neither lost nor left behind.
    caret(&mut ui, &solving, 0);
    compose(&mut ui, "hao", false);
    pick(&mut ui, &solving, 1, Side::Ours, 0..1);
    assert_eq!(result(&mut ui, &solving), "haoone\n\ntwo\nleft\nthree\n");
    ui.write("!");
    assert_eq!(states(&mut ui, &solving)[0], State::Open);
}

#[gpui_kit::test]
fn the_next_conflict_is_the_next_open_one(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.txt", TWO);
    let current = |ui: &mut Ui| solving.read_with(ui.cx, |solving, _| solving.current());
    let step = |ui: &mut Ui, step| ui.with(|_, cx| solving.update(cx, |solving, cx| solving.step(step, cx)));
    assert_eq!(current(&mut ui), Some(0));
    step(&mut ui, Step::Next);
    assert_eq!(current(&mut ui), Some(1));
    pick(&mut ui, &solving, 0, Side::Ours, 0..2);
    step(&mut ui, Step::Previous);
    assert_eq!(current(&mut ui), Some(1), "the other one is decided");
    // Who clicks into one looks at it.
    caret(&mut ui, &solving, "one\nou".len());
    assert_eq!(current(&mut ui), Some(0));
}

fn long(lines: usize) -> String {
    (0..lines)
        .map(|n| match n % 400 {
            200 => format!("<<<<<<< a\n    let n{n} = 1;\n=======\n    let n{n} = 2;\n>>>>>>> b\n"),
            _ => format!("fn f{n}(a: usize) -> usize {{ a + {n} /* \"text\" */ }}\n"),
        })
        .collect()
}

#[gpui_kit::test]
fn colours_arrive_in_a_long_file(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.rs", &long(20_000));
    let is_painted =
        |cx: &mut TestAppContext| solving.read_with(cx, |solving, cx| solving.field().read(cx).is_painted());
    common::place::until(ui.cx, "all is painted", is_painted);
    // From here on everything is a comment.
    ui.write("/* ");
    common::place::until(ui.cx, "all is painted again", is_painted);
    result(&mut ui, &solving);
}

/// `cargo test --release -p gitgud-native --test merge -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "measures"]
fn twenty_thousand_lines_stay_quick(cx: &mut TestAppContext) {
    let (mut ui, solving) = open(cx, "a.rs", &long(20_000));
    let is_painted =
        |cx: &mut TestAppContext| solving.read_with(cx, |solving, cx| solving.field().read(cx).is_painted());
    common::place::until(ui.cx, "all is painted", is_painted);
    let mut slowest = Duration::ZERO;
    for (what, at) in [("at the start", 0), ("in the middle", 500_000), ("at the end", usize::MAX)] {
        let at = at.min(result(&mut ui, &solving).len());
        caret(&mut ui, &solving, at);
        for key in ["a", "\"", "/*"] {
            let mut longest = Duration::ZERO;
            for _ in 0..20 {
                let start = Instant::now();
                ui.at_once(|window, cx| window.input(key, cx));
                longest = longest.max(start.elapsed());
                ui.wait(1);
            }
            println!("{what}, {key}: at most {longest:?} with the picture");
            slowest = slowest.max(longest);
        }
    }
    assert!(slowest < Duration::from_millis(16), "{slowest:?}");
}
