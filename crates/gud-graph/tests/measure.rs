//! Speed and memory, for a person to read: `cargo test -p gud-graph --release
//! --test measure -- --ignored --nocapture`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gud_graph::builder::Step;
use gud_graph::geometry::{fit_lanes, ROW_HEIGHT};
use gud_graph::paint::{band, View};
use gud_graph::{GraphModel, LaneBuilder, ModelBuilder, NewCommit, Oid};

/// Counts what is allocated.
struct Counting;
static IN_USE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_USE.fetch_add(layout.size(), Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        System.dealloc(at, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const RUNS: usize = 15;

fn oid(n: usize) -> Oid {
    let mixed = (n as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    Oid::from_hex(&format!("{mixed:016x}{n:024x}")).unwrap()
}

/// `lanes` branches side by side that take turns, and merge one another now and
/// then; `stale` more start within the first commits and only end at the last.
fn history(commits: usize, lanes: usize, stale: usize) -> Vec<(Oid, Vec<Oid>)> {
    let parent = |row: usize| oid(row.min(commits - 1));
    let row = |row: usize| {
        let mut parents = Vec::new();
        if row < stale {
            parents.push(parent(commits - 1));
        } else if row + 1 < commits {
            parents.push(parent(row + lanes));
            if row.is_multiple_of(7) && lanes > 1 {
                parents.push(parent(row + 1 + row % (lanes - 1)));
            }
        }
        (oid(row), parents)
    };
    (0..commits).map(row).collect()
}

fn model(history: &[(Oid, Vec<Oid>)]) -> GraphModel {
    let mut builder = ModelBuilder::new(None, None, vec![], []);
    let authors: Vec<_> = (0..200).map(|n| (format!("Author {n}"), format!("a{n}@test.invalid"))).collect();
    let mut subject = String::new();
    for (row, (oid, parents)) in history.iter().enumerate() {
        subject.clear();
        write!(subject, "Say what commit {row} changes, in as many letters as usual").unwrap();
        let (author_name, author_email) = &authors[row * 7 % 200];
        let time = 1_700_000_000 - row as i64;
        builder.push(&NewCommit { oid: *oid, parents, author_name, author_email, time, subject: &subject });
    }
    builder.finish(true)
}

/// Median, least and most in milliseconds.
fn time<T>(mut run: impl FnMut() -> T) -> String {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            black_box(run());
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    format!("{:8.3} ({:.3} to {:.3})", times[RUNS / 2], times[0], times[RUNS - 1])
}

#[test]
#[ignore = "measures, checks nothing"]
fn speed_and_memory() {
    for (commits, lanes, stale) in [
        (100_000, 1, 0),
        (100_000, 5, 0),
        (100_000, 20, 0),
        (100_000, 100, 0),
        (100_000, 500, 0),
        (100_000, 5, 5_000),
        (1_000_000, 5, 0),
    ] {
        let history = history(commits, lanes, stale);
        println!("{commits} commits, {lanes} branches, {stale} stale");
        let place = || {
            let (mut builder, mut step) = (LaneBuilder::new(vec![]), Step::default());
            history.iter().for_each(|(oid, parents)| builder.push(oid, parents, &mut step));
            builder.lanes()
        };
        println!("  lanes           {} ms", time(place));
        if commits <= 100_000 {
            println!("  whole model     {} ms", time(|| model(&history)));
        }
        let before = IN_USE.load(Ordering::Relaxed);
        let model = model(&history);
        let bytes = IN_USE.load(Ordering::Relaxed) - before;
        println!("  memory          {:8.0} bytes for each commit", bytes as f64 / commits as f64);
        println!("  copy the model  {} ms", time(|| model.clone()));

        let has = |author: u32| author.is_multiple_of(3);
        let lanes = model.lanes_for(0);
        // A tall window; the band as wide as it gets by itself, and with all lanes.
        for width in [413.0, 16.0 + 9.0 * f64::from(lanes)] {
            let mut view = View {
                width,
                height: 1400.0,
                scroll: 0.0,
                pan: 0.0,
                scale: fit_lanes(lanes, width),
                changes: true,
                pictures: Some(&has),
            };
            let mut at = 0;
            let mut paint = || {
                // Somewhere else each time.
                at = (at + commits / 16 + 77) % commits;
                view.scroll = at as f64 * ROW_HEIGHT * 0.99;
                band(&model, view.rows(model.len()), &view)
            };
            let strokes = paint().strokes.len();
            println!("  paint {width:6.0} px {} ms, {strokes} strokes", time(paint));
        }
    }
}
