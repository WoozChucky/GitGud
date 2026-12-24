//! `app/ui/i18n/cases.json` is read here and by `app/ui/i18n/i18n.test.ts`.

use std::fmt::Display;

use gud_i18n::{resolve_locale, Texts, LANGUAGES};
use serde_json::Value;

fn cases(kind: &str) -> Vec<Value> {
    let all: Value = serde_json::from_str(include_str!("../../../app/ui/i18n/cases.json")).unwrap();
    all[kind].as_array().unwrap().clone()
}

/// All texts of a language file, with the whole key.
fn texts(locale: &str) -> Vec<(String, String)> {
    fn walk(tree: &Value, before: &str, found: &mut Vec<(String, String)>) {
        for (name, value) in tree.as_object().unwrap() {
            assert!(!name.contains('.'), "{before}{name} cannot be found by its key");
            match value.as_str() {
                Some(text) => found.push((format!("{before}{name}"), text.to_owned())),
                None => walk(value, &format!("{before}{name}."), found),
            }
        }
    }
    let file = format!("{}/../../app/ui/i18n/{locale}.json", env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    walk(&serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap(), "", &mut found);
    found
}

#[test]
fn the_locale_is_chosen_as_on_the_web() {
    for case in cases("locales") {
        let got = resolve_locale(case["saved"].as_str(), case["system"].as_str().unwrap());
        assert_eq!(got, case["locale"].as_str().unwrap(), "{case}");
    }
}

#[test]
fn texts_are_the_same_as_on_the_web() {
    for case in cases("texts") {
        let texts = Texts::new(case["locale"].as_str().unwrap());
        let key = case["key"].as_str().unwrap();
        let want = case["text"].as_str().unwrap();
        let Some(values) = case["vars"].as_object() else {
            assert_eq!(texts.get(key), want, "{case}");
            continue;
        };
        let values: Vec<(&str, Box<dyn Display>)> = values
            .iter()
            .map(|(name, value)| {
                let value: Box<dyn Display> = match value {
                    Value::String(text) => Box::new(text.clone()),
                    Value::Number(number) => match number.as_i64() {
                        Some(whole) => Box::new(whole),
                        None => Box::new(number.as_f64().unwrap()),
                    },
                    other => panic!("{other}"),
                };
                (name.as_str(), value)
            })
            .collect();
        let values: Vec<(&str, &dyn Display)> =
            values.iter().map(|(name, value)| (*name, &**value)).collect();
        assert_eq!(texts.with(key, &values), want, "{case}");
    }
}

#[test]
fn times_are_told_as_on_the_web() {
    for case in cases("ago") {
        let texts = Texts::new(case["locale"].as_str().unwrap());
        let got = texts.ago(case["seconds"].as_i64().unwrap());
        assert_eq!(got.as_deref(), case["text"].as_str(), "{case}");
    }
}

#[test]
fn every_text_of_each_language_file_is_found() {
    let english = texts("en");
    assert!(english.len() > 800);
    for (locale, _) in LANGUAGES {
        let here = Texts::new(locale);
        let all = texts(locale);
        assert_eq!(all.len(), english.len(), "{locale}");
        for (key, text) in all {
            assert_eq!(here.get(&key), text, "{key} in {locale}");
        }
    }
}

#[test]
fn every_language_file_is_offered() {
    let folder = std::fs::read_dir(format!("{}/../../app/ui/i18n", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let names = folder.map(|file| file.unwrap().file_name().into_string().unwrap());
    let mut files: Vec<_> = names
        .filter_map(|name| Some(name.strip_suffix(".json").filter(|name| *name != "cases")?.to_owned()))
        .collect();
    files.sort();
    assert_eq!(files, LANGUAGES.iter().map(|(locale, _)| *locale).collect::<Vec<_>>());
    // The names are those of the web interface.
    let web =
        std::fs::read_to_string(format!("{}/../../app/ui/app/i18n.ts", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let web = web.lines().find(|line| line.starts_with("export const LANGUAGES")).unwrap();
    for (locale, name) in LANGUAGES {
        assert!(
            web.contains(&format!("{locale}: '{name}'")) || web.contains(&format!("'{locale}': '{name}'")),
            "{name}"
        );
    }
}
