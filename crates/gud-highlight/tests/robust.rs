//! Whatever a repository contains: an answer, soon, and in little memory.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gud_highlight::{Highlighter, LanguageId, State, Style, Token, MAX_LINE};

/// Unoptimised code gets more time; see `TIME_LIMIT` in `grammar.rs`. So the
/// 50 ms are only checked by `cargo test -p gud-highlight --release --test
/// robust`, which takes about 15 seconds. The usual run finds what hangs.
const LIMIT: Duration = Duration::from_millis(if cfg!(debug_assertions) { 2000 } else { 50 });

/// Repeated, these make rules look ahead in vain, nest, or go in circles.
const UNITS: &[&str] = &[
    "a",
    "A",
    "1",
    " ",
    "\t",
    "é",
    "😀",
    "\u{2028}",
    "_",
    "-",
    ".",
    ":",
    ",",
    ";",
    "=",
    "+",
    "*",
    "/",
    "\\",
    "|",
    "<",
    ">",
    "(",
    ")",
    "[",
    "]",
    "{",
    "}",
    "\"",
    "'",
    "`",
    "#",
    "$",
    "%",
    "@",
    "&",
    "!",
    "?",
    "~",
    "^",
    "a ",
    "a-",
    "a.",
    "a:",
    "a=",
    "a(",
    "a<",
    "1.",
    "1e",
    "0x",
    "\\a",
    "\\\\",
    "\"a",
    "\"a\"",
    "'a'",
    "/*",
    "*/",
    "//",
    "<!--",
    "-->",
    "<a ",
    "<a>",
    "</a>",
    "<?",
    "<?php ?>",
    "<script>",
    "<style>a{}</style>",
    "<script></script>",
    "{{",
    "}}",
    "{%",
    "${",
    "$(",
    "#{",
    "@{",
    "\"\"\"",
    "'''",
    "```",
    "``",
    "()",
    "[]",
    "{}",
    "[a](b)",
    "**a**",
    "(*",
    "*)",
    "{-",
    "=>",
    "->",
    "::",
    "%(",
    "q(",
    "r#",
    "R\"a(",
    "<<A",
    "=begin",
    "begin ",
    "end ",
    "if ",
    "a\"b",
    " \"",
    " '",
    "- ",
    "a: ",
    ": ",
    ".. ",
    "a`",
    "_a",
    "a_b ",
    "/a/",
];

fn long(unit: &str) -> String {
    unit.repeat((MAX_LINE - 1) / unit.encode_utf16().count())
}

/// The texts of the references, line by line.
fn texts(language: LanguageId) -> Vec<Vec<String>> {
    let file = format!("{}/tests/reference/{}.json", env!("CARGO_MANIFEST_DIR"), language.name());
    let reference: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let lines = |file: &serde_json::Value| {
        let lines = file["lines"].as_array().unwrap().iter();
        lines.map(|line| line[0].as_str().unwrap().to_string()).collect()
    };
    reference["files"].as_array().unwrap().iter().map(lines).collect()
}

/// Checks what must hold for every answer.
fn line(highlighter: &Highlighter, text: &str, state: &State) -> (Vec<Token>, State, Duration) {
    let began = Instant::now();
    let (tokens, after) = highlighter.line(text, state);
    let took = began.elapsed();
    for token in &tokens {
        assert!(text.is_char_boundary(token.start as usize), "{token:?} in {text:?}");
        assert!((token.start as usize) < text.len().max(1), "{token:?} in {text:?}");
    }
    assert!(
        tokens.windows(2).all(|two| two[0].start < two[1].start && two[0].style != two[1].style),
        "{tokens:?}"
    );
    assert!(tokens.first().is_none_or(|first| first.start == 0), "{tokens:?} in {text:?}");
    (tokens, after, took)
}

/// Does something for every language and its position, four at a time.
fn each_language(run: impl Fn(usize, LanguageId) + Sync) {
    let languages: Vec<_> = LanguageId::all().collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                let Some(&language) = languages.get(at) else { break };
                run(at, language);
            });
        }
    });
}

/// The slowest lines, for every language with every `step`th of the units.
fn slowest(step: usize) -> Vec<(Duration, &'static str, String)> {
    let slowest = Mutex::new(Vec::new());
    each_language(|at, language| {
        let highlighter = Highlighter::new(language);
        let mut state = State::default();
        // Compiles most of the grammar; that happens once.
        line(&highlighter, UNITS.concat().as_str(), &state);
        // Real text without its line breaks, as from a minifier, and patterns.
        let folded = texts(language).into_iter().map(|lines| lines.join(" ") + " ");
        let units: Vec<String> = folded.chain(UNITS.iter().map(|unit| unit.to_string())).collect();
        for unit in units.iter().skip(at % step).step_by(step) {
            let text = long(unit);
            let after = highlighter.line(&text, &State::default()).1;
            // From the beginning, and in whatever the lines before have opened.
            for from in [&State::default(), &after, &state] {
                // Other programs run too: a line is as slow as its fastest run.
                let mut took = Duration::MAX;
                for _ in 0..4 {
                    took = took.min(line(&highlighter, &text, from).2);
                    if took < LIMIT / 2 {
                        break;
                    }
                }
                slowest.lock().unwrap().push((took, language.name(), unit.chars().take(20).collect()));
            }
            state = after;
        }
    });
    let mut slowest = slowest.into_inner().unwrap();
    slowest.sort();
    slowest.reverse();
    println!("{:#?}", &slowest[..10]);
    slowest
}

#[test]
fn no_line_takes_long() {
    let slowest = slowest(if cfg!(debug_assertions) { 96 } else { 16 });
    assert!(slowest[0].0 < LIMIT, "{:?}", &slowest[..5]);
}

/// Before a release or after an update of Monaco.
#[test]
#[ignore = "takes minutes"]
fn no_line_takes_long_with_any_unit() {
    let slowest = slowest(1);
    assert!(slowest[0].0 < LIMIT, "{:?}", &slowest[..5]);
}

/// The same numbers every time.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % end
    }
}

fn all_lines(language: LanguageId, text: &str) -> State {
    let highlighter = Highlighter::new(language);
    text.split('\n').fold(State::default(), |state, text| line(&highlighter, text, &state).1)
}

#[test]
fn random_bytes_are_fine() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for language in LanguageId::all() {
        for _ in 0..4 {
            let bytes: Vec<u8> = (0..1500).map(|_| random.below(256) as u8).collect();
            all_lines(language, &String::from_utf8_lossy(&bytes));
            // More of what grammars look for.
            let ascii: String = (0..1500).map(|_| char::from(random.below(128) as u8)).collect();
            all_lines(language, &ascii);
            let units: String = (0..400)
                .map(|_| if random.below(9) == 0 { "\n" } else { UNITS[random.below(UNITS.len())] })
                .collect();
            all_lines(language, &units);
        }
    }
}

/// The texts of the references, which begin and end anywhere.
#[test]
fn cut_files_are_fine() {
    let mut random = Random(42);
    for language in LanguageId::all() {
        for lines in texts(language) {
            let text: Vec<char> = lines.join("\n").chars().collect();
            for _ in 0..3 {
                let (one, other) = (random.below(text.len()), random.below(text.len()));
                let cut: String = text[one.min(other)..one.max(other)].iter().collect();
                all_lines(language, &cut);
                // All on one line, too.
                all_lines(language, &cut.replace('\n', " "));
            }
        }
    }
}

/// Languages in languages in languages, for every language as the innermost.
#[test]
fn deep_embeds_are_fine() {
    let hosts = [
        "markdown",
        "html",
        "php",
        "razor",
        "handlebars",
        "twig",
        "liquid",
        "mdx",
        "pug",
        "restructuredtext",
    ];
    for language in LanguageId::all() {
        let name = language.name();
        let open =
            format!("```{name}\n<script type=\"{name}\">\n<style>\n<?php\n{{{{\n@{{\n``` {name}\n~~~html\n");
        let text = open.repeat(30) + "x = \"a\" /* b\n" + &"```\n</script>\n</style>\n?>\n}}\n}\n".repeat(30);
        all_lines(language, &text);
        for host in hosts {
            let one = format!("```{name}\n<script type=\"text/{name}\">\nx = 1\n</script>\n```\n");
            all_lines(LanguageId::named(host).unwrap(), &one.repeat(3));
        }
    }
}

/// What is opened on every line and never closed.
#[test]
fn state_stays_small() {
    each_language(|_, language| {
        let highlighter = Highlighter::new(language);
        for unit in
            ["{", "(", "[", "<a>", "/*", "(*", "${", "#{", "{{", "\"${", "`${", "begin ", "<<A", "${`"]
        {
            let text = unit.repeat(400);
            let mut state = State::default();
            for _ in 0..4 {
                state = line(&highlighter, &text, &state).1;
            }
            // A state says how large it is when it is written out.
            let size = format!("{state:?}").len();
            assert!(size < 400_000, "{} after {unit:?}: {size}", language.name());
        }
    });
}

/// Ends that are part of the text need a pattern each: many of them on a line,
/// one on each line, and one as long as a line.
#[test]
fn ends_from_the_text_are_fine() {
    let forms = [
        "R\"@(x)@\" ",
        "<<@ ",
        "<<'@' ",
        "$$@$$ ",
        "$@$ ",
        "%q@ ",
        "<@>",
        "<@ ",
        "[=@[ ",
        "\"\"\"@",
        "q@",
        "{%@%}",
        "`@",
    ];
    let longest = Mutex::new((Duration::ZERO, "", ""));
    let step = if cfg!(debug_assertions) { 6 } else { 1 };
    each_language(|at, language| {
        let highlighter = Highlighter::new(language);
        for form in forms.into_iter().skip(at % step).step_by(step) {
            line(&highlighter, &form.replace('@', "ab"), &State::default());
            let count = if cfg!(debug_assertions) { 40 } else { 900 };
            let many: String = (0..count).map(|i| form.replace('@', &format!("a{i}"))).collect();
            let huge = form.replace('@', &"ab".repeat(9900));
            let mut state = State::default();
            for text in [&many, &huge, &huge, &many] {
                let from = state;
                let (_, after, mut took) = line(&highlighter, text, &from);
                for _ in 0..3 {
                    if took < LIMIT / 2 {
                        break;
                    }
                    took = took.min(line(&highlighter, text, &from).2);
                }
                state = after;
                let mut longest = longest.lock().unwrap();
                *longest = (*longest).max((took, language.name(), form));
            }
            for i in 0..40 {
                state = line(&highlighter, &form.replace('@', &format!("b{i}")), &state).1;
            }
        }
    });
    let longest = longest.into_inner().unwrap();
    println!("{longest:?}");
    assert!(longest.0 < LIMIT, "{longest:?}");
}

/// A state belongs to its language, but a mistake must do no harm.
#[test]
fn a_state_of_another_language_is_fine() {
    let states: Vec<State> =
        LanguageId::all().map(|language| all_lines(language, "/* a \"b ${ <!-- ```js\n(* {{ x")).collect();
    for language in LanguageId::all() {
        let highlighter = Highlighter::new(language);
        for state in &states {
            line(&highlighter, "a = \"b\" */ --> ${ 1 }", state);
        }
    }
}

/// A key or a hash in a settings file. The rule for `name =` must not read the
/// rest of such a word again from each of its letters.
#[test]
fn a_long_word_keeps_its_colours() {
    let highlighter = Highlighter::new(LanguageId::named("ini").unwrap());
    for unit in ["3f9ad07be1c25846", "bfadcekmqzjwvhts"] {
        let text = format!("key={}", unit.repeat(1_240));
        // Other programs run too: one of the runs is quick enough.
        let found = (0..5).find_map(|_| highlighter.names(&text, &State::default()));
        let (names, _) = found.unwrap_or_else(|| panic!("plain with {unit}"));
        assert_eq!(names[0], (0, "key.ini".to_string()));
        assert_eq!(names[1], (3, "delimiter.ini".to_string()));
    }
}

#[test]
fn a_line_that_is_too_long_is_plain_and_changes_nothing() {
    let highlighter = Highlighter::new(LanguageId::named("rust").unwrap());
    let state = line(&highlighter, "/* open", &State::default()).1;
    let plain = [Token { start: 0, style: Style::PLAIN }];
    for text in ["*/ ".repeat(MAX_LINE), "é*/".repeat(MAX_LINE / 3 + 1), "😀".repeat(MAX_LINE / 2)] {
        let (tokens, after, _) = line(&highlighter, &text, &state);
        assert_eq!(tokens, plain);
        assert_ne!(line(&highlighter, "x", &after).0, plain, "still in the comment");
    }
    assert_ne!(line(&highlighter, &"😀".repeat(MAX_LINE / 2 - 1), &state).0, plain);
}
