//! Compares with what the Monaco that GitGud ships computed for the same
//! texts. `tools/diff-reference` makes the files in `reference`.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use gud_diff::{
    diff, find, BadPattern, Diff, Layout, Options, Position, Query, Reveal, Row, Rows, Span, Text,
};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;

struct Pair {
    name: String,
    old: Text,
    new: Text,
    monaco: Value,
}

fn lines(file: &str) -> Vec<Value> {
    let text =
        std::fs::read_to_string(format!("{}/tests/reference/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn pairs() -> Vec<Pair> {
    let monaco = lines("monaco.jsonl");
    let pairs = lines("pairs.jsonl");
    assert_eq!(pairs.len(), monaco.len() - 1, "run tools/diff-reference/run.mjs");
    let pair = |(pair, monaco): (Value, &Value)| {
        assert_eq!(pair["name"], monaco["name"]);
        let old = pair["old"].as_str().unwrap();
        // The new text is stored as edits of the old one: line, lines removed, lines added.
        let mut lines: Vec<&str> = old.split('\n').collect();
        for edit in pair["edits"].as_array().unwrap().iter().rev() {
            let at = edit[0].as_u64().unwrap() as usize;
            let added = edit[2].as_array().unwrap().iter().map(|line| line.as_str().unwrap());
            lines.splice(at..at + edit[1].as_u64().unwrap() as usize, added);
        }
        Pair {
            name: pair["name"].as_str().unwrap().into(),
            old: Text::new(old),
            new: Text::new(lines.join("\n")),
            monaco: monaco.clone(),
        }
    };
    pairs.into_iter().zip(&monaco[1..]).map(pair).collect()
}

fn compare(pair: &Pair) -> Diff {
    let found = diff(&pair.old, &pair.new, &Options::default(), &AtomicBool::new(false)).unwrap();
    assert!(found.complete, "{}", pair.name);
    found
}

/// Lists where both differ, the first ten by name.
fn report(what: &str, pairs: &[Pair], ours: impl Fn(&Pair) -> Value, theirs: impl Fn(&Pair) -> Value) {
    let mut differ = Vec::new();
    for pair in pairs {
        let (ours, theirs) = (ours(pair), theirs(pair));
        if ours != theirs {
            differ.push(format!("{}\n    here:   {ours}\n    Monaco: {theirs}", pair.name));
        }
    }
    println!("{what}: {} of {} pairs are equal", pairs.len() - differ.len(), pairs.len());
    assert!(
        differ.is_empty(),
        "{what}: {} of {} pairs differ\n{}",
        differ.len(),
        pairs.len(),
        differ[..differ.len().min(10)].join("\n")
    );
}

/// Monaco counts lines and columns from 1.
fn numbers(span: &Span) -> [u32; 4] {
    let Span { start: Position { line, column }, end } = span;
    [line + 1, column + 1, end.line + 1, end.column + 1]
}

#[test]
fn the_reference_is_from_the_monaco_that_ships() {
    let vendored = std::fs::read_to_string(format!(
        "{}/../../app/frontend/vendor/README.md",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let version = vendored.split("| `monaco-editor` | ").nth(1).unwrap().split(' ').next().unwrap();
    for file in ["monaco.jsonl", "searches.jsonl"] {
        assert_eq!(lines(file)[0]["monaco"], version, "run tools/diff-reference/run.mjs");
    }
}

#[test]
fn every_pair_gives_monacos_result() {
    let pairs = pairs();
    assert!(pairs.len() >= 500);
    let changes = |pair: &Pair| {
        let change = |change: &gud_diff::Change| {
            let inner: Vec<_> =
                change.inner.iter().map(|(old, new)| [numbers(old), numbers(new)].concat()).collect();
            json!([change.old.start + 1, change.old.end + 1, change.new.start + 1, change.new.end + 1, inner])
        };
        compare(pair).changes.iter().map(change).collect()
    };
    report("changes", &pairs, changes, |pair| pair.monaco["changes"].clone());
    report(
        "lines",
        &pairs,
        |pair| json!([pair.old.len(), pair.new.len()]),
        |pair| pair.monaco["lines"].clone(),
    );
}

#[test]
fn every_pair_hides_the_lines_monaco_hides() {
    let hidden = |pair: &Pair| {
        let found = compare(pair);
        let reveal = Reveal::new(&found);
        for layout in [Layout::Inline, Layout::SideBySide] {
            let rows = Rows::new(&found, layout, &reveal);
            let bars: Vec<_> = (0..rows.len())
                .filter_map(|n| rows.get(n))
                .filter(|row| matches!(row, Row::Hidden { .. }))
                .collect();
            let regions: Vec<_> =
                (0..reveal.regions().len() as u32).map(|region| Row::Hidden { region }).collect();
            assert_eq!(bars, regions, "{}", pair.name);
        }
        let lines = |hidden: fn(&gud_diff::Region) -> std::ops::Range<u32>| {
            reveal
                .regions()
                .iter()
                .map(|region| json!([hidden(region).start + 1, hidden(region).end]))
                .collect::<Value>()
        };
        json!([lines(|region| region.hidden_old()), lines(|region| region.hidden_new())])
    };
    report("hidden lines", &pairs(), hidden, |pair| pair.monaco["hidden"].clone());
}

#[test]
fn every_pair_lines_up_as_in_monaco() {
    let gaps = |pair: &Pair| {
        let found = compare(pair);
        let mut reveal = Reveal::new(&found);
        for region in 0..reveal.regions().len() as u32 {
            reveal.show_all(region);
        }
        let rows = Rows::new(&found, Layout::SideBySide, &reveal);
        let mut gaps: [Vec<[u32; 2]>; 2] = Default::default();
        let mut above = [0, 0];
        for row in (0..rows.len()).filter_map(|n| rows.get(n)) {
            let lines = match row {
                Row::Context { old, new } => [Some(old), Some(new)],
                Row::Pair { old, new } => [old, new],
                _ => panic!("{}: {row:?} side by side", pair.name),
            };
            for ((line, gaps), above) in lines.into_iter().zip(&mut gaps).zip(&mut above) {
                match (line, gaps.last_mut()) {
                    (Some(line), _) => {
                        assert_eq!(line, *above, "{}: every line once and in order", pair.name);
                        *above += 1;
                    }
                    (None, Some([after, count])) if after == above => *count += 1,
                    (None, _) => gaps.push([*above, 1]),
                }
            }
        }
        json!(gaps)
    };
    // In a new file GitGud hides the empty line that Monaco shows as removed.
    let pairs: Vec<Pair> = pairs().into_iter().filter(|pair| !pair.old.is_empty()).collect();
    report("gaps", &pairs, gaps, |pair| pair.monaco["gaps"].clone());
}

#[test]
fn every_search_finds_what_monaco_finds() {
    let searches = lines("searches.jsonl");
    let texts = searches[0]["texts"].as_object().unwrap();
    let mut differ = Vec::new();
    for search in &searches[1..] {
        let text = Text::new(texts[search["text"].as_str().unwrap()].as_str().unwrap());
        for (name, case, word) in
            [("any", false, false), ("case", true, false), ("word", false, true), ("both", true, true)]
        {
            let place = |line: usize| Position {
                line: search["within"][line].as_u64().unwrap() as u32 - 1,
                column: search["within"][line + 1].as_u64().unwrap() as u32 - 1,
            };
            let within = search["within"].is_array().then(|| Span { start: place(0), end: place(2) });
            let query = Query {
                text: search["query"].as_str().unwrap().into(),
                regex: search["regex"].as_bool().unwrap(),
                case,
                word,
                within,
            };
            let ours = match find(&text, &query, &AtomicBool::new(false)) {
                // JavaScript refuses it too. Not so if it is `TooCostly`.
                Err(BadPattern::Syntax) => json!("bad"),
                Err(other) => json!(format!("{other:?}")),
                Ok(found) if found.len() > 60 => {
                    let found: Vec<_> = found.iter().map(numbers).collect();
                    json!({ "count": found.len(), "first": found[..40], "last": found.last() })
                }
                Ok(found) => found.iter().map(numbers).collect(),
            };
            let theirs = search.get(name).unwrap_or(&search["any"]);
            if ours != *theirs {
                differ.push(format!(
                    "{query:?} in {}\n    here:   {ours}\n    Monaco: {theirs}",
                    search["text"]
                ));
            }
        }
    }
    let count = 4 * (searches.len() - 1);
    println!("searches: {} of {count} are equal", count - differ.len());
    assert!(
        differ.is_empty(),
        "{} of {count} searches differ\n{}",
        differ.len(),
        differ[..differ.len().min(10)].join("\n")
    );
}
