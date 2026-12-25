//! How long the window does not answer. Tests elsewhere measure letters by a
//! rule, which costs nothing. Here Windows does it, as in the program.
//!
//! What counts is a build with `--release`; without it, only that nothing takes
//! seconds.

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use common::Ui;
use gitgud_native::app::{DraftKey, Moment};
use gitgud_native::ui::{in_sight, CommentTexts, Comments, Markdown};
use gpui_kit::{
    div, point, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, Platform as _, Render,
    ScrollHandle, SharedString, Task, TestAppContext, TestDispatcher, Window,
};
use gpui_platform_windows::WindowsPlatform;
use gud_integrations::{Comment, UserRef};
use gud_markdown::Breaks;

/// One picture of a screen with 60 Hz.
const PICTURE: Duration = Duration::from_millis(if cfg!(debug_assertions) { 600 } else { 16 });

/// Something in a place that scrolls, or nothing yet.
struct Page<T> {
    focus: FocusHandle,
    scroll: ScrollHandle,
    shown: Option<Entity<T>>,
    /// When each picture began.
    begun: Rc<RefCell<Vec<Instant>>>,
}

impl<T: 'static> Focusable for Page<T> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<T: Render> Render for Page<T> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.begun.borrow_mut().push(Instant::now());
        let place = div().id("page").w_full().h(px(600.)).overflow_y_scroll().track_scroll(&self.scroll);
        div()
            .size_full()
            .track_focus(&self.focus)
            .child(place.children(self.shown.clone()))
            .child(in_sight(&self.scroll))
    }
}

/// With the letters of Windows.
fn with_letters(test: impl FnOnce(&mut TestAppContext)) {
    let letters = WindowsPlatform::new(false).unwrap().text_system();
    let dispatcher = TestDispatcher::new(0);
    let mut cx = TestAppContext::build_with_text_system(dispatcher, None, letters);
    test(&mut cx);
    cx.run_until_parked();
    cx.quit();
}

struct Bench<'a, T> {
    ui: Ui<'a>,
    page: Entity<Page<T>>,
    scroll: ScrollHandle,
    begun: Rc<RefCell<Vec<Instant>>>,
}

impl<T: Render> Bench<'_, T> {
    fn new(cx: &mut TestAppContext) -> Bench<'_, T> {
        let (scroll, begun) = (ScrollHandle::new(), Rc::default());
        let (ui, page) = Ui::open(cx, |_, cx| Page {
            focus: cx.focus_handle(),
            scroll: scroll.clone(),
            shown: None,
            begun: Rc::clone(&begun),
        });
        Bench { ui, page, scroll, begun }
    }

    /// The longest time in which the window did not answer, until there is
    /// nothing more to draw. A window of a test draws one picture after the
    /// other where that of the program answers in between.
    fn takes(&mut self, act: impl FnOnce(&mut Ui)) -> Duration {
        self.begun.borrow_mut().clear();
        let mut longest = Duration::ZERO;
        let mut now = Instant::now();
        act(&mut self.ui);
        loop {
            let end = Instant::now();
            let mut begun = self.begun.take();
            // What was done belongs to the first picture.
            for next in begun.drain(..).skip(1).chain([end]) {
                longest = longest.max(next - now);
                now = next;
            }
            // Only what asks for another picture by itself.
            self.ui.cx.run_until_parked();
            if self.begun.borrow().is_empty() {
                return longest;
            }
        }
    }

    fn draws(&mut self) -> Duration {
        self.takes(|ui| {
            ui.time(|window, _| window.refresh());
        })
    }

    fn scrolls_to(&mut self, part: f32) -> Duration {
        self.scroll.set_offset(self.scroll.max_offset() * -part);
        self.draws()
    }

    fn shows(&mut self, view: Option<Entity<T>>) -> Duration {
        self.scroll.set_offset(point(px(0.), px(0.)));
        let page = self.page.clone();
        self.takes(|ui| {
            ui.time(|_, cx| {
                page.update(cx, |page, cx| {
                    page.shown = view;
                    cx.notify();
                });
            });
        })
    }

    /// Nothing is there, and the letters are forgotten.
    fn clears(&mut self) {
        self.shows(None);
        for _ in 0..2 {
            self.draws();
        }
    }
}

/// No two parts are the same: a line that was drawn before costs nothing.
fn many(count: usize, part: impl Fn(usize) -> String) -> String {
    (0..count).map(part).collect()
}

fn hostile() -> Vec<(&'static str, String)> {
    let row = |cell: &dyn Fn(usize) -> String| format!("|{}\n", many(40, |at| format!("{}|", cell(at))));
    let head = row(&|_| "h".into()) + &row(&|_| "-".into());
    let words = |count, from: usize| many(count, |at| format!("word{} ", from + at));
    let usual = |at| format!("Some **text** {at} with a [link](https://a.test/{at}) and `code`.\n\n");
    let numbers = "٠١٢٣٤٥٦٧٨٩";
    let arabic = |at: usize| numbers.chars().nth(at % 10).unwrap();
    let emoji = |at: usize| char::from_u32(0x1f600 + at as u32 % 60).unwrap();
    vec![
        ("as usual", many(14_000, usual)),
        ("words", words(120_000, 0)),
        ("one word", many(200_000, |at| at.to_string())),
        ("links", many(5_000, |at| format!("[a{at}](https://a.test) "))),
        ("marks", many(12_000, |at| format!("*a* **b** `{at}` ~~d~~ "))),
        ("faces", many(60_000, |at| format!("{}{}", emoji(at), emoji(at / 60)))),
        ("families", many(8_000, |at| format!("👩‍👩‍👧‍👦🏳️‍🌈{at}"))),
        ("arabic", many(9_000, |at| format!("السلام عليكم {} ", arabic(at)))),
        ("chinese", many(300_000, |at| char::from_u32(0x4e00 + (at * 7) as u32 % 20_000).unwrap().into())),
        ("many accents", format!("a{}", "\u{301}".repeat(100_000))),
        ("headings", many(60_000, |at| format!("# a{at}\n"))),
        ("line breaks", many(120_000, |at| format!("a{at}\n"))),
        ("lists", many(20_000, |at| format!("{}- a{at}\n", " ".repeat((at % 30) * 2)))),
        ("quotes", many(4_000, |at| format!("{}x{at}\n\n", "> ".repeat(20)))),
        ("code", format!("```\n{}\n```", many(80_000, |at| format!("let a = {at};\n")))),
        ("small blocks of code", many(20_000, |at| format!("```\nab{at}\n```\n\n"))),
        ("small tables", many(13_000, |at| format!("|a|b|\n|-|-|\n|{at}|2|\n\n"))),
        ("many cells", head.clone() + &many(3_000, |line| row(&|at| (line * at).to_string()))),
        ("wide cells", head.clone() + &many(40, |line| format!("|{}|b|c|\n", words(280, line * 280)))),
        ("wide columns", head + &many(4, |line| row(&|at| words(200, (line * 40 + at) * 200)))),
    ]
}

/// The first picture as well as those after it.
#[test]
fn a_text_of_any_kind_does_not_hold_up_the_window() {
    with_letters(|cx| {
        let mut bench = Bench::<Markdown>::new(cx);
        let mut slow = Vec::new();
        for (name, text) in hostile() {
            let text = SharedString::from(text);
            let mut best = [Duration::MAX; 4];
            for _ in 0..3 {
                // Another job of this computer can be in the way, but not always.
                let view =
                    bench.ui.cx.update(|cx| cx.new(|cx| Markdown::new(text.clone(), Breaks::Kept, cx)));
                bench.ui.cx.run_until_parked();
                let first = bench.shows(Some(view));
                let next = bench.draws();
                let below = bench.scrolls_to(0.5);
                let narrower = bench.takes(|ui| {
                    ui.time_width(900.);
                });
                bench.takes(|ui| {
                    ui.time_width(1000.);
                });
                bench.clears();
                for (best, took) in best.iter_mut().zip([first, next, below, narrower]) {
                    *best = took.min(*best);
                }
            }
            let [first, next, below, narrower] = best;
            println!("{name:22} first {first:>9.1?} next {next:>9.1?} below {below:>9.1?} narrower {narrower:>9.1?}");
            if best.iter().any(|took| *took > PICTURE) {
                slow.push(name);
            }
        }
        assert!(slow.is_empty(), "too slow: {slow:?}");
    });
}

const COMMON: &str = "的一是在不了有和人这中大为上个国我以要他时来用们生到作地于出就分对成会可主发年动同工也能下过子说产种面\
    而方后多定行学法所民得经十三之进着等部度家电力里如水化高自二理起小物现实加量都两体制机当使点从业本去把性好应开它合还因由其些\
    然前外天政四日那社义事平形相全表间样与关各重新线内数正心反你明看原又么利比或但质气第向道命此变条只没结解问意建月公无系军很\
    情者最立代想已通并提直题党程展五果料象员革位入常文总次品式活设及管特件长求老头基资边流路级少图山统接知较将组见计别她手角期\
    根论运农指几九区强放决西被干做必战先回则任取据处队南给色光门即保治北造百规热领七海口东导器压志世金增争济阶油思术极交受联";

type Part = Box<dyn Fn(usize) -> String>;

/// What the numbers of `lines::cost` come from.
#[test]
#[ignore = "only prints how long it takes"]
fn a_line_takes() {
    with_letters(|cx| {
        let mut ui = Bench::<Markdown>::new(cx).ui;
        let faces = |at: usize| char::from_u32(0x1f600 + at as u32 % 80).unwrap().to_string();
        let kinds: Vec<(&str, Part)> = vec![
            ("letters", Box::new(|at| char::from(b'a' + (at * at % 26) as u8).into())),
            ("chinese", Box::new(|at| char::from_u32(0x4e00 + (at * at) as u32 % 20_000).unwrap().into())),
            ("common", Box::new(|at| COMMON.chars().nth((at * 31) % COMMON.chars().count()).unwrap().into())),
            ("again", Box::new(|at| COMMON.chars().nth((at * 37) % COMMON.chars().count()).unwrap().into())),
            ("arabic", Box::new(|at| char::from_u32(0x628 + (at * at) as u32 % 18).unwrap().into())),
            ("faces", Box::new(faces)),
            ("families", Box::new(|at| format!("👩‍👩‍👧‍👦{}", at % 7))),
            ("accents", Box::new(|at| if at % 50 == 0 { "a".into() } else { "\u{301}".into() })),
            ("breaks", Box::new(|at| format!("{at}\n"))),
            ("signs", Box::new(|at| ["→", "✓", "●", "│"][at % 4].into())),
        ];
        for (name, kind, family) in kinds.iter().map(|(name, kind)| (name, kind, "Segoe UI")).chain([
            (&"yahei", &kinds[2].1, "Microsoft YaHei UI"),
            (&"yahei2", &kinds[3].1, "Microsoft YaHei UI"),
            (&"emoji fam", &kinds[6].1, "Segoe UI Emoji"),
            (&"symbol", &kinds[9].1, "Segoe UI Symbol"),
        ]) {
            for count in [100, 400, 1600] {
                let text = SharedString::from(many(count, |at| kind(at + count)));
                let run = |len| gpui_kit::TextRun {
                    len,
                    font: gpui_kit::font(family),
                    color: gpui_kit::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let took = ui.time(|window, _| {
                    let system = window.text_system();
                    let runs = [run(text.len())];
                    system.shape_text(text.clone(), px(13.), &runs, Some(px(900.)), None).unwrap();
                });
                println!("{name:10} {count:5}: {:>8.2} us each", took.as_secs_f64() * 1e6 / count as f64);
            }
        }
        for count in [50, 100, 200, 400, 800, 1600] {
            let text = SharedString::from(many(count, |at| format!("{:03}", (at * 7 + count) % 1000)));
            let runs: Vec<_> = (0..count)
                .map(|at| gpui_kit::TextRun {
                    len: 3,
                    font: gpui_kit::font("Segoe UI"),
                    color: if at % 2 == 0 { gpui_kit::black() } else { gpui_kit::red() },
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                })
                .collect();
            let took = ui.time(|window, _| {
                window.text_system().shape_text(text, px(13.), &runs, Some(px(900.)), None).unwrap();
            });
            println!("marks      {count:5}: {:>8.2} us each", took.as_secs_f64() * 1e6 / count as f64);
        }
    });
}

/// As many as are read at most.
#[test]
fn a_long_discussion_does_not_hold_up_the_window() {
    with_letters(|cx| {
        let mut bench = Bench::<Comments>::new(cx);
        let text = "Some **text** with a [link](https://a.test) and `code`, and more of it, which goes on \
                    for a while.\n\n- one\n- two\n\n";
        let comment = |at: usize| Comment {
            id: at.to_string(),
            author: UserRef { login: "ada".into(), avatar_url: None },
            body: format!("{at} {}", text.repeat(1 + at % 5)),
            created_at: "2001-09-09T12:00:00Z".into(),
        };
        let all: Vec<_> = (0..500).map(comment).collect();
        let mut best = [Duration::MAX; 5];
        for round in 0..3 {
            let all = all.clone();
            let mut view = None;
            let made = bench.ui.time(|window, cx| {
                let key = DraftKey::new("C:/a", format!("pull {round}"), cx);
                let texts = CommentTexts {
                    empty: "None".into(),
                    placeholder: "Say it".into(),
                    send: "Comment".into(),
                };
                let send = |_, _: &mut App| Task::ready(Err("no".into()));
                view = Some(cx.new(|cx| {
                    let mut view = Comments::new("comments", key, texts, send, window, cx);
                    view.set(Moment::now(), all, cx);
                    view
                }));
            });
            // Most are read beside the window, for which a test has no thread.
            bench.ui.cx.run_until_parked();
            let first = bench.shows(view);
            let below = bench.scrolls_to(0.5);
            for _ in 0..4 {
                bench.scrolls_to(1.);
            }
            let next = bench.draws();
            bench.ui.click("Say it");
            let letter = bench.takes(|ui| {
                ui.time(|window, cx| {
                    use gpui_kit::test::TestWindowExt as _;
                    window.input("a", cx);
                });
            });
            bench.clears();
            for (best, took) in best.iter_mut().zip([made, first, below, next, letter]) {
                *best = took.min(*best);
            }
        }
        println!(
            "500 comments: made {:?} first {:?} below {:?} next {:?} letter {:?}",
            best[0], best[1], best[2], best[3], best[4]
        );
        assert!(best.iter().all(|took| *took <= PICTURE), "{best:?}");
        if !cfg!(debug_assertions) {
            assert!(best[4] < PICTURE / 2, "a letter takes {:?}", best[4]);
        }
    });
}
