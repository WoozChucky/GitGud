//! The languages Monaco knows and how a file, a fence or a script finds its own.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::grammar::Grammar;

/// One of Monaco's languages that has colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LanguageId(u8);

#[derive(Debug, Deserialize)]
struct Entry {
    id: String,
    grammar: Option<String>,
    extensions: Vec<String>,
    names: Vec<String>,
    mimes: Vec<String>,
    brackets: Vec<(String, String)>,
}

#[derive(Debug, Deserialize)]
struct List {
    monaco: String,
    /// In the order Monaco registers them: the first with an extension has it.
    languages: Vec<Entry>,
}

struct Registry {
    list: List,
    /// Where two languages share a name, the later one has it.
    by_name: HashMap<String, usize>,
    by_mime: HashMap<String, usize>,
    /// By the position of the language. Those that share a grammar have it
    /// twice; no file needs both.
    grammars: Vec<OnceLock<Option<Grammar>>>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        // Part of the program, and read by the tests: a failure would mean no colours at all.
        let list = serde_json::from_str(include_str!("../grammars/languages.json"))
            .unwrap_or(List { monaco: String::new(), languages: Vec::new() });
        let (mut by_name, mut by_mime) = (HashMap::new(), HashMap::new());
        for (at, language) in list.languages.iter().enumerate() {
            by_name.extend(language.names.iter().map(|name| (name.clone(), at)));
            by_mime.extend(language.mimes.iter().map(|mime| (mime.clone(), at)));
        }
        let grammars = list.languages.iter().map(|_| OnceLock::new()).collect();
        Registry { list, by_name, by_mime, grammars }
    })
}

/// The one language that Monaco has no grammar for but a scanner.
const JSON: &str = "json";

impl LanguageId {
    fn at(position: usize) -> Option<LanguageId> {
        let language = registry().list.languages.get(position)?;
        let coloured = language.grammar.is_some() || language.id == JSON;
        coloured.then(|| u8::try_from(position).ok().map(LanguageId)).flatten()
    }

    /// Every language with colours.
    pub fn all() -> impl Iterator<Item = LanguageId> {
        (0..registry().list.languages.len()).filter_map(LanguageId::at)
    }

    /// By the name a Markdown fence or a `type` attribute gives: an id, another
    /// name in any case, or a MIME type.
    pub fn named(name: &str) -> Option<LanguageId> {
        let registry = registry();
        let known = registry.by_name.get(&name.to_lowercase()).or_else(|| registry.by_mime.get(name));
        known.and_then(|&at| LanguageId::at(at))
    }

    fn entry(self) -> Option<&'static Entry> {
        registry().list.languages.get(usize::from(self.0))
    }

    /// Monaco's name for it, such as `rust`.
    pub fn name(self) -> &'static str {
        self.entry().map_or("", |language| &language.id)
    }

    /// The pairs of brackets the editor matches, opening one first.
    pub fn brackets(self) -> &'static [(String, String)] {
        self.entry().map_or(&[], |language| &language.brackets)
    }

    pub(crate) fn is_json(self) -> bool {
        self.name() == JSON
    }

    /// Compiled when first asked for, and kept.
    pub(crate) fn grammar(self) -> Option<&'static Grammar> {
        let slot = registry().grammars.get(usize::from(self.0))?;
        slot.get_or_init(|| self.compile().ok()).as_ref()
    }

    pub(crate) fn compile(self) -> Result<Grammar, String> {
        #[cfg(test)]
        crate::regex::held::compiles(crate::regex::held::Kind::Grammar);
        let name = self.entry().and_then(|language| language.grammar.as_deref()).ok_or("no grammar")?;
        Grammar::new(source(name).ok_or("no such file")?)
    }
}

/// The language of a file, by the rule of the web interface: only what follows
/// the last dot of its name counts. `Dockerfile`, `Makefile` and scripts that
/// name their interpreter in the first line are plain there, so they are here;
/// `_first_line` is taken so that callers need not change when both learn it.
pub fn language_of(path: &str, _first_line: &str) -> Option<LanguageId> {
    let name = path.rsplit('/').next()?;
    let extension = name.get(name.rfind('.')?..)?.to_lowercase();
    let languages = &registry().list.languages;
    LanguageId::at(languages.iter().position(|language| language.extensions.contains(&extension))?)
}

/// The version of Monaco the grammars are from.
#[doc(hidden)]
pub fn monaco_version() -> &'static str {
    &registry().list.monaco
}

macro_rules! sources {
    ($($name:literal,)*) => {
        fn source(name: &str) -> Option<&'static str> {
            match name {
                $($name => Some(include_str!(concat!("../grammars/", $name, ".json"))),)*
                _ => None,
            }
        }
        #[cfg(test)]
        const SOURCES: &[&str] = &[$($name),*];
    };
}

sources! {
    "abap",
    "aes",
    "apex",
    "azcli",
    "bat",
    "bicep",
    "c",
    "cameligo",
    "clojure",
    "coffeescript",
    "csharp",
    "csp",
    "css",
    "cypher",
    "dart",
    "dockerfile",
    "ecl",
    "elixir",
    "flow9",
    "freemarker2",
    "freemarker2.tag-angle.interpolation-bracket",
    "freemarker2.tag-angle.interpolation-dollar",
    "freemarker2.tag-auto.interpolation-bracket",
    "freemarker2.tag-bracket.interpolation-bracket",
    "freemarker2.tag-bracket.interpolation-dollar",
    "fsharp",
    "go",
    "graphql",
    "handlebars",
    "hcl",
    "html",
    "ini",
    "java",
    "javascript",
    "julia",
    "kotlin",
    "less",
    "lexon",
    "liquid",
    "lua",
    "m3",
    "markdown",
    "mdx",
    "mips",
    "msdax",
    "mysql",
    "objective-c",
    "pascal",
    "pascaligo",
    "perl",
    "pgsql",
    "php",
    "pla",
    "postiats",
    "powerquery",
    "powershell",
    "proto",
    "pug",
    "python",
    "qsharp",
    "r",
    "razor",
    "redis",
    "redshift",
    "restructuredtext",
    "ruby",
    "rust",
    "sb",
    "scala",
    "scheme",
    "scss",
    "shell",
    "sol",
    "sparql",
    "sql",
    "st",
    "swift",
    "systemverilog",
    "tcl",
    "twig",
    "typescript",
    "typespec",
    "vb",
    "wgsl",
    "xml",
    "yaml",
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_of(path: &str) -> Option<&'static str> {
        language_of(path, "").map(LanguageId::name)
    }

    #[test]
    fn the_last_extension_decides() {
        assert_eq!(name_of("src/main.rs"), Some("rust"));
        assert_eq!(name_of("A/B.TSX"), Some("typescript"));
        assert_eq!(name_of("page.html.liquid"), Some("liquid"));
        assert_eq!(name_of("site.pp"), Some("pascal"), "the first language that lists it");
        assert_eq!(name_of(".gitconfig"), Some("ini"));
        assert_eq!(name_of("package.json"), Some("json"));
        for plain in ["Dockerfile", "a.b/Makefile", "notes.txt", "Cargo.toml", "x.", "", "/", ".", "a.TcPOU"]
        {
            assert_eq!(name_of(plain), None, "{plain}");
        }
        assert_eq!(language_of("run", "#!/usr/bin/env python"), None);
    }

    #[test]
    fn languages_have_other_names() {
        let named = |name| LanguageId::named(name).map(LanguageId::name);
        assert_eq!(named("JS"), Some("javascript"));
        assert_eq!(named("text/css"), Some("css"));
        assert_eq!(named("C++"), Some("cpp"));
        assert_eq!(named("plaintext"), None);
        assert_eq!(named("nope"), None);
    }

    #[test]
    fn every_grammar_is_in_the_program_and_compiles() {
        let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/grammars")).unwrap();
        let mut files: Vec<_> = files.map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
        files.retain(|name| !matches!(name.as_str(), "languages.json" | "theme.json"));
        files.sort();
        let sources: Vec<_> = SOURCES.iter().map(|name| format!("{name}.json")).collect();
        assert_eq!(files, sources);
        assert_eq!(LanguageId::all().count(), 90);
        for language in LanguageId::all().filter(|language| !language.is_json()) {
            language
                .compile()
                .and_then(|grammar| grammar.check())
                .unwrap_or_else(|reason| panic!("{}: {reason}", language.name()));
        }
    }

    /// `cargo test -p gud-highlight --release --lib -- --ignored --nocapture`
    #[test]
    #[ignore = "measures, checks nothing"]
    fn compile_times() {
        println!(
            "{:46} {:>10} {:>10} {:>10}   all patterns at once: min, median, max ms",
            "language", "min", "median", "max"
        );
        let mut sums = [0.0; 7];
        for language in LanguageId::all().filter(|language| !language.is_json()) {
            let (mut read, mut all) = (Vec::new(), Vec::new());
            for sum in &mut sums {
                let began = std::time::Instant::now();
                let grammar = language.compile().unwrap();
                read.push(began.elapsed().as_secs_f64() * 1e3);
                grammar.check().unwrap();
                all.push(began.elapsed().as_secs_f64() * 1e3);
                *sum += began.elapsed().as_secs_f64() * 1e3;
            }
            read.sort_by(f64::total_cmp);
            all.sort_by(f64::total_cmp);
            let name = language.name();
            println!(
                "{name:46} {:10.2} {:10.2} {:10.2}   {:6.1} {:6.1} {:6.1}",
                read[0], read[3], read[6], all[0], all[3], all[6]
            );
        }
        sums.sort_by(f64::total_cmp);
        println!("all languages: {:.0} to {:.0} ms, median {:.0}", sums[0], sums[6], sums[3]);
    }

    #[test]
    fn brackets_come_with_the_language() {
        assert_eq!(LanguageId::named("xml").unwrap().brackets(), [("<".to_string(), ">".to_string())]);
    }
}
