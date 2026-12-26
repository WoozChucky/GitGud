//! The first line of a language in a program: its grammar is still to be
//! compiled. Alone in this file, because every other test would compile it.

use std::sync::Barrier;
use std::time::{Duration, Instant};

use gud_highlight::{Highlighter, LanguageId, State};

/// Half of the time limit for a line, see `TIME_LIMIT` in `grammar.rs`.
const SLOW: Duration = Duration::from_millis(if cfg!(debug_assertions) { 250 } else { 17 });

type Names = Option<Vec<(u32, String)>>;

/// Real text without its line breaks, `length` characters of it.
fn folded(language: &str, length: usize) -> String {
    let file = format!("{}/tests/reference/{language}.json", env!("CARGO_MANIFEST_DIR"));
    let reference: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let files = reference["files"].as_array().unwrap().iter();
    let lines = files.flat_map(|file| file["lines"].as_array().unwrap());
    let text: String = lines.map(|line| line[0].as_str().unwrap().to_string() + " ").collect();
    text.chars().cycle().take(length).collect()
}

/// Each line on a thread of its own, all at once.
fn together(highlighter: Highlighter, lines: &[&str]) -> Vec<(Names, Duration)> {
    let start = Barrier::new(lines.len());
    let one = |line: &str| {
        start.wait();
        let began = Instant::now();
        let names = highlighter.names(line, &State::default()).map(|(names, _)| names);
        (names, began.elapsed())
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = lines.iter().map(|line| scope.spawn(|| one(line))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    })
}

/// Colours that are missing once are missing for as long as the file is shown.
/// The tests in `grammar.rs` check the same with a pattern that takes long to
/// compile; this is what really happens.
#[test]
fn the_first_line_looks_like_every_other() {
    for language in ["html", "twig", "freemarker2"] {
        let highlighter = Highlighter::new(LanguageId::named(language).unwrap());
        let (short, long) = (folded(language, 5_000), folded(language, 19_900));
        let lines = [&*short, &*long, &*short, &*long];
        let first = together(highlighter, &lines);
        let later: Vec<_> = (0..5).map(|_| together(highlighter, &lines)).collect();
        println!("{language}: {:?} at first", first.iter().map(|(_, took)| *took).max());
        for (at, (first, _)) in first.iter().enumerate() {
            let same = later
                .iter()
                .filter_map(|later| later[at].0.as_ref())
                .all(|later| Some(later) == first.as_ref());
            // Other programs can take so much of the computer that a line runs
            // out of time by itself. Then it is slow later, too.
            let busy = later.iter().any(|later| later[at].0.is_none() || later[at].1 > SLOW);
            assert!(same || first.is_none() && busy, "{language}, line {at}: other colours at first");
        }
    }
}
