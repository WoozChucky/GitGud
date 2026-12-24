//! Speed, for a person to read: `cargo test -p gud-highlight --release --test
//! measure -- --ignored --nocapture`. With GUD_HIGHLIGHT_CORPUS set, of the files
//! in there; see `tools/highlight-reference.mjs`.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use gud_highlight::{Highlighter, LanguageId, State};
use serde_json::Value;

const RUNS: usize = 7;

/// Colours all texts of a language, in milliseconds.
fn run(language: &str, texts: &[Vec<String>]) -> f64 {
    let highlighter = Highlighter::new(LanguageId::named(language).unwrap());
    let began = Instant::now();
    for text in texts {
        let mut state = State::default();
        for line in text {
            state = std::hint::black_box(highlighter.line(line, &state)).1;
        }
    }
    began.elapsed().as_secs_f64() * 1e3
}

#[test]
#[ignore = "measures, checks nothing"]
fn speed() {
    let read = |path: &Path| serde_json::from_str::<Value>(&std::fs::read_to_string(path).unwrap()).unwrap();
    let references: Vec<Value> = match std::env::var_os("GUD_HIGHLIGHT_CORPUS") {
        Some(file) => read(Path::new(&file)).as_array().unwrap().clone(),
        None => {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reference");
            let files = std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path());
            files.filter(|file| !file.ends_with("monaco.json")).map(|file| read(&file)).collect()
        }
    };
    let mut texts: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for reference in &references {
        let files = reference["files"].as_array().unwrap().iter().map(|file| {
            let lines = file["lines"].as_array().unwrap().iter();
            lines.map(|line| line[0].as_str().unwrap().to_string()).collect()
        });
        texts.entry(reference["language"].as_str().unwrap().into()).or_default().extend(files);
    }
    // The first run compiles what the text needs of the grammar.
    let first: Vec<f64> = texts.iter().map(|(language, texts)| run(language, texts)).collect();
    let mut all = [0.0; RUNS];
    let mut bytes = 0;
    println!(
        "{:46} {:>7} {:>9} {:>9} {:>9} {:>10}",
        "language", "KB", "min MB/s", "median", "max", "compile ms"
    );
    for ((language, texts), first) in texts.iter().zip(first) {
        let size: usize = texts.iter().flatten().map(|line| line.len() + 1).sum();
        let mut runs: Vec<f64> = (0..RUNS).map(|_| run(language, texts)).collect();
        all.iter_mut().zip(&runs).for_each(|(all, run)| *all += run);
        bytes += size;
        runs.sort_by(f64::total_cmp);
        let speed = |ms: f64| size as f64 / 1e3 / ms;
        let (fast, middle, slow) = (runs[0], runs[RUNS / 2], runs[RUNS - 1]);
        let compile = first - middle;
        let kb = size as f64 / 1e3;
        println!(
            "{language:46} {kb:7.0} {:9.1} {:9.1} {:9.1} {compile:10.1}",
            speed(slow),
            speed(middle),
            speed(fast)
        );
    }
    all.sort_by(f64::total_cmp);
    let speed = |ms: f64| bytes as f64 / 1e3 / ms;
    let (fast, middle, slow) = (all[0], all[RUNS / 2], all[RUNS - 1]);
    println!(
        "{} KB: {:.1} to {:.1} MB/s, median {:.1}",
        bytes / 1000,
        speed(slow),
        speed(fast),
        speed(middle)
    );
}
