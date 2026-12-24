//! The same colours as Monaco. The references are its own answers; how to make
//! them again is in `tools/highlight-reference.mjs`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};

use gud_highlight::{colour, language_of, Highlighter, LanguageId, Rgb, State, Style};
use serde::Deserialize;

#[derive(Deserialize)]
struct Reference {
    language: String,
    names: Vec<String>,
    files: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    /// Each line with offsets and names in turn; `null` where Monaco fails.
    lines: Vec<(String, Option<Vec<u32>>)>,
}

/// What Monaco says about itself.
#[derive(Deserialize)]
struct Monaco {
    version: String,
    languages: Vec<Language>,
    /// For each token name the colour and the font: 1 is italic, 2 bold.
    styles: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Language {
    id: String,
    extensions: Vec<String>,
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reference")
}

fn read<T: for<'a> Deserialize<'a>>(file: &Path) -> T {
    let text = std::fs::read_to_string(file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", file.display()))
}

fn references() -> Vec<Reference> {
    let files = std::fs::read_dir(folder()).unwrap().map(|file| file.unwrap().path());
    let mut files: Vec<_> = files.filter(|file| !file.ends_with("monaco.json")).collect();
    files.sort();
    files.iter().map(|file| read(file)).collect()
}

fn highlighter(language: &str) -> Highlighter {
    Highlighter::new(LanguageId::named(language).unwrap_or_else(|| panic!("{language} is not known")))
}

#[derive(Default)]
struct Count {
    files: usize,
    lines: usize,
    differ: usize,
}

/// Compares every line; the first differences go into `report`.
fn compare(reference: &Reference, count: &mut Count, report: &mut String) {
    let highlighter = highlighter(&reference.language);
    let start = count.differ;
    for file in &reference.files {
        count.files += 1;
        let mut state = State::default();
        for (number, (line, expected)) in file.lines.iter().enumerate() {
            count.lines += 1;
            let expected: Option<Vec<(u32, String)>> = expected.as_ref().map(|list| {
                list.chunks(2).map(|token| (token[0], reference.names[token[1] as usize].clone())).collect()
            });
            let found = highlighter.names(line, &state);
            let same = found.as_ref().map(|(names, _)| names) == expected.as_ref();
            if !same {
                count.differ += 1;
                if count.differ - start <= 3 {
                    let found = found.as_ref().map(|(names, _)| names);
                    let shown: String = line.chars().take(200).collect();
                    writeln!(
                        report,
                        "{} {}:{}: {shown:?}\n  Monaco {expected:.400?}\n  here   {found:.400?}",
                        reference.language,
                        file.name,
                        number + 1
                    )
                    .unwrap();
                }
            }
            if let Some((_, after)) = found {
                state = after;
            }
        }
    }
}

fn check(references: impl Iterator<Item = Reference>) -> BTreeMap<String, Count> {
    let mut counts: BTreeMap<String, Count> = BTreeMap::new();
    let mut report = String::new();
    for reference in references {
        compare(&reference, counts.entry(reference.language.clone()).or_default(), &mut report);
    }
    let mut table = String::from("language                                        files   lines  differ\n");
    for (language, count) in &counts {
        writeln!(table, "{language:46} {:6} {:7} {:7}", count.files, count.lines, count.differ).unwrap();
    }
    println!("{table}");
    let differ: usize = counts.values().map(|count| count.differ).sum();
    assert!(differ == 0, "{differ} lines differ\n{table}\n{report}");
    counts
}

/// No language is an exception: were there one, it would have to be named here
/// with the reason.
#[test]
fn every_line_has_monacos_tokens() {
    let counts = check(references().into_iter());
    for language in LanguageId::all() {
        let files = counts.get(language.name()).map_or(0, |count| count.files);
        assert!(files >= 3, "only {files} files for {}", language.name());
    }
}

/// For comparisons too large to commit, see `tools/highlight-reference.mjs`.
#[test]
#[ignore = "needs a file made by tools/highlight-reference.mjs in GUD_HIGHLIGHT_CORPUS"]
fn a_large_corpus() {
    let file = std::env::var_os("GUD_HIGHLIGHT_CORPUS").expect("GUD_HIGHLIGHT_CORPUS");
    let corpus: Vec<Reference> = read(Path::new(&file));
    check(corpus.into_iter());
}

/// `line` gives what is seen: stretches of one look, with offsets in bytes.
#[test]
fn lines_look_as_in_monaco() {
    let monaco: Monaco = read(&folder().join("monaco.json"));
    let look = |style: Style| {
        let Rgb { red, green, blue } = colour(style);
        format!("#{red:02x}{green:02x}{blue:02x}/{}", u8::from(style.italic()) + 2 * u8::from(style.bold()))
    };
    let plain = &monaco.styles[""];
    let mut seen = 0;
    for reference in references() {
        let highlighter = highlighter(&reference.language);
        for file in &reference.files {
            let mut state = State::default();
            for (line, tokens) in &file.lines {
                let units: Vec<usize> = line
                    .char_indices()
                    .flat_map(|(at, c)| {
                        std::iter::once(at).chain((1..c.len_utf16()).map(move |_| at + c.len_utf8()))
                    })
                    .chain([line.len()])
                    .collect();
                let mut expected: Vec<(usize, &str)> = Vec::new();
                for token in tokens.as_deref().unwrap_or(&[0, u32::MAX]).chunks(2) {
                    let start = units[token[0] as usize];
                    let name = reference.names.get(token[1] as usize).map_or("", String::as_str);
                    let style = monaco.styles.get(name).unwrap_or(plain);
                    if expected.last().is_some_and(|&(last, _)| last == start) {
                        expected.pop();
                    }
                    if start < line.len() && expected.last().is_none_or(|&(_, last)| last != style) {
                        expected.push((start, style));
                    }
                }
                let (found, after) = highlighter.line(line, &state);
                let found: Vec<(usize, String)> =
                    found.iter().map(|token| (token.start as usize, look(token.style))).collect();
                let found: Vec<(usize, &str)> =
                    found.iter().map(|(start, look)| (*start, look.as_str())).collect();
                assert_eq!(found, expected, "{} {}: {line:?}", reference.language, file.name);
                seen += found.len();
                state = after;
            }
        }
    }
    assert!(seen > 10_000, "only {seen} stretches");
}

/// The rule of `languageOf` in `app/ui/features/diff/monaco.ts`, with the list
/// Monaco gives when asked.
#[test]
fn files_have_the_language_of_the_web_interface() {
    let monaco: Monaco = read(&folder().join("monaco.json"));
    let extensions: Vec<&String> =
        monaco.languages.iter().flat_map(|language| &language.extensions).collect();
    assert!(extensions.len() > 150);
    for extension in extensions {
        for path in [format!("folder.rs/file{extension}"), format!("a.b{}", extension.to_uppercase())] {
            let end = &path[path.rfind('.').unwrap()..].to_lowercase();
            let first = monaco.languages.iter().find(|language| language.extensions.contains(end));
            let expected = first.map(|language| language.id.as_str()).filter(|&id| id != "plaintext");
            assert_eq!(language_of(&path, "").map(LanguageId::name), expected, "{path}");
        }
    }
    // JSON alone is at another place here, and shares no extension.
    let coloured: BTreeSet<&str> = monaco
        .languages
        .iter()
        .map(|language| language.id.as_str())
        .filter(|&id| id != "plaintext")
        .collect();
    assert_eq!(LanguageId::all().map(LanguageId::name).collect::<BTreeSet<_>>(), coloured);
}

/// The grammars and the references each say which Monaco they are from. After an
/// update both have to be made again, also when no grammar changed: Monaco's own
/// part of the work is ported by hand here.
#[test]
fn grammars_and_references_are_from_the_monaco_in_use() {
    const HOW: &str = "after an update of Monaco replace its files, run \
                       `node tools/export-grammars.mjs`, then `node tools/highlight-reference.mjs`";
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Monaco is not a package here but a folder, whose version stands beside it.
    let notes = std::fs::read_to_string(root.join("app/frontend/vendor/README.md")).unwrap();
    let row =
        notes.lines().find(|line| line.contains("| `monaco-editor` |")).expect("a row for monaco-editor");
    let version = row.split('|').nth(3).map(str::trim).unwrap();
    assert_eq!(gud_highlight::monaco_version(), version, "the grammars are from another version: {HOW}");
    let monaco: Monaco = read(&folder().join("monaco.json"));
    assert_eq!(monaco.version, version, "the references are from another version: {HOW}");
    // Should it become a package, that version counts.
    let package: serde_json::Value = read(&root.join("package.json"));
    for list in ["dependencies", "devDependencies"] {
        if let Some(package) = package[list].get("monaco-editor") {
            assert_eq!(package, version, "{HOW}");
        }
    }
}
