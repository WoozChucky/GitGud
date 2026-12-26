//! The same output has to look the same in both interfaces. What xterm.js
//! makes of it is in `tests/reference`, whose README lists what differs on
//! purpose. Nor may it matter where the output was cut.

use std::path::Path;
use std::time::Instant;

use serde_json::Value;

use super::{fed, Fed, PIECES};
use crate::{Cell, Rgb, Row, Snapshot, Theme, Underline, Width};

fn reference(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reference").join(name)
}

fn read(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(reference(name)).unwrap()).unwrap()
}

/// As make.mjs writes a cell's style.
fn style(cell: &Cell) -> String {
    let theme = Theme::default();
    let name = |colour: Rgb| match colour {
        _ if colour == theme.foreground => "text".into(),
        _ if colour == theme.background => "back".into(),
        Rgb { r, g, b } => format!("{r:02x}{g:02x}{b:02x}"),
    };
    let has = cell.attributes;
    let underline = match has.underline {
        Underline::None => "",
        Underline::Single => "u1",
        Underline::Double => "u2",
        Underline::Wavy => "u3",
        Underline::Dotted => "u4",
        Underline::Dashed => "u5",
    };
    let letters = [
        ("b", has.bold),
        ("d", has.dim),
        ("i", has.italic),
        (underline, true),
        ("h", has.hidden),
        ("s", has.struck),
    ];
    let letters: String = letters.iter().filter(|(_, on)| *on).map(|(letter, _)| *letter).collect();
    let back = cell.background.map_or("-".into(), name);
    format!("{} {back} {letters}", name(cell.foreground)).trim_end().to_owned()
}

fn row(row: &Row) -> Value {
    let (mut text, mut styles) = (String::new(), Vec::<(usize, String)>::new());
    for cell in &row.cells {
        if cell.width != Width::Rest {
            text.push(cell.character);
            text.extend(cell.more.iter().flat_map(|more| &more.marks));
        }
        let style = style(cell);
        match styles.last_mut() {
            Some((columns, last)) if *last == style => *columns += 1,
            _ => styles.push((1, style)),
        }
    }
    let plain = styles.len() == 1 && styles[0].1 == "text -";
    let styles: Vec<_> = styles.iter().map(|(columns, style)| format!("{columns} {style}")).collect();
    let styles = if plain { String::new() } else { styles.join(",") };
    let text = text.trim_end();
    if row.wrapped {
        serde_json::json!([text, styles, true])
    } else {
        serde_json::json!([text, styles])
    }
}

/// Cells and rows that were compared, and what was different.
#[derive(Default)]
struct Compared {
    looks: usize,
    rows: usize,
    different: Vec<String>,
}

impl Compared {
    fn look(&mut self, name: &str, fed: &mut Fed, expected: &Value, everything: bool) {
        use alacritty_terminal::grid::Scroll;
        let mut snapshot = Snapshot::default();
        fed.emulator.own.picture = None;
        fed.emulator.snapshot(&mut snapshot, Instant::now());
        let mut rows: Vec<Value> = Vec::new();
        if everything {
            for offset in (1..=snapshot.history).rev() {
                fed.emulator.term.scroll_display(Scroll::Bottom);
                fed.emulator.term.scroll_display(Scroll::Delta(offset as i32));
                rows.push(row(&fed.snapshot().rows[0]));
            }
            fed.emulator.term.scroll_display(Scroll::Bottom);
        }
        rows.extend(snapshot.rows.iter().map(row));
        while rows.last().is_some_and(|row| *row == serde_json::json!(["", ""])) {
            rows.pop();
        }
        let cursor = fed.emulator.term.grid().cursor.point;
        let cursor = serde_json::json!([cursor.line.0, cursor.column.0]);
        self.looks += 1;
        let mut differs = |what: &str, ours: &Value, theirs: &Value| {
            if ours != theirs {
                self.different.push(format!("{name}, {what}\n   ours: {ours}\n  xterm: {theirs}"));
            }
        };
        differs("history", &snapshot.history.into(), &expected["history"]);
        differs("cursor", &cursor, &expected["cursor"]);
        let theirs = expected["rows"].as_array().unwrap();
        for at in 0..rows.len().max(theirs.len()) {
            let (ours, theirs) =
                (rows.get(at).unwrap_or(&Value::Null), theirs.get(at).unwrap_or(&Value::Null));
            differs(&format!("row {at}"), ours, theirs);
        }
        self.rows += rows.len();
    }

    fn done(self, what: &str) {
        println!("{what}: {} looks, {} rows, {} differences", self.looks, self.rows, self.different.len());
        assert!(self.different.is_empty(), "{}", self.different.join("\n"));
    }
}

#[test]
fn recorded_sessions_look_the_same() {
    let mut compared = Compared::default();
    let mut names: Vec<_> = std::fs::read_dir(reference("sessions"))
        .unwrap()
        .map(|entry| entry.unwrap().path().file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    assert!(names.len() >= 20, "{names:?}");
    for name in names {
        let bytes = std::fs::read(reference(&format!("sessions/{name}.bin"))).unwrap();
        let looks = read(&format!("expected/{name}.json"));
        let looks = looks.as_array().unwrap();
        for piece in PIECES {
            let mut fed = fed(80, 24, "");
            let mut from = 0;
            for (at, look) in looks.iter().enumerate() {
                let to = look["bytes"].as_u64().unwrap() as usize;
                fed.feed_cut(&bytes[from..to], piece);
                from = to;
                let name = format!("{name} after {to} bytes, {piece} at once");
                compared.look(&name, &mut fed, look, at + 1 == looks.len());
            }
            assert_eq!(from, bytes.len());
        }
    }
    compared.done("sessions");
}

fn streams(file: &str) {
    let mut compared = Compared::default();
    for stream in read(file).as_array().unwrap() {
        let size = |name: &str| stream[name].as_u64().unwrap() as u16;
        let (columns, rows, output) = (size("columns"), size("screen"), stream["output"].as_str().unwrap());
        for piece in PIECES {
            let mut fed = fed(columns, rows, "");
            fed.feed_cut(output.as_bytes(), piece);
            let name = format!("{}, {columns}x{rows}, {piece} bytes at once, {output:?}", stream["name"]);
            compared.look(&name, &mut fed, stream, true);
        }
    }
    compared.done(file);
}

#[test]
fn streams_made_by_hand_look_the_same() {
    streams("streams.json");
}

#[test]
fn random_streams_look_the_same() {
    streams("random.json");
}

#[test]
fn long_streams_look_the_same() {
    streams("long.json");
}
