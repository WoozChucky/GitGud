//! What GitGud says, in each of its languages. The texts are those of the web
//! interface, from `app/ui/i18n`, and follow its rules in `app/ui/app/i18n.ts`;
//! `cases.json` next to the texts is tested on both sides.

#![deny(clippy::unwrap_used, clippy::indexing_slicing)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::indexing_slicing))]

use std::collections::HashMap;
use std::fmt::{Display, Write};

use serde_json::Value;

/// Named in their own language, for whoever cannot read the current one.
pub const LANGUAGES: &[(&str, &str)] =
    &[("en", "English"), ("es", "Español"), ("pt-PT", "Português (Portugal)")];

const ENGLISH: &str = include_str!("../../../app/ui/i18n/en.json");

fn file(locale: &str) -> &'static str {
    match locale {
        "es" => include_str!("../../../app/ui/i18n/es.json"),
        "pt-PT" => include_str!("../../../app/ui/i18n/pt-PT.json"),
        _ => ENGLISH,
    }
}

/// The saved locale, else the system language when shipped, else English.
///
/// `system` is the display language of Windows (`GetUserDefaultUILanguage`),
/// which the web interface follows too, not the regional format.
pub fn resolve_locale(saved: Option<&str>, system: &str) -> &'static str {
    let language = |code: &str| code.split('-').next().unwrap_or("").to_lowercase();
    let find = |wanted: &dyn Fn(&str) -> bool| {
        LANGUAGES.iter().map(|(locale, _)| *locale).find(|locale| wanted(locale))
    };
    find(&|locale| Some(locale) == saved)
        .or_else(|| find(&|locale| language(locale) == language(system)))
        .unwrap_or("en")
}

/// The texts of one language. Make new ones when the language changes.
pub struct Texts {
    /// By their whole key, like `common.save`. English where the language has
    /// no text of its own.
    texts: HashMap<String, String>,
}

impl Texts {
    /// English for a locale that is not in [`LANGUAGES`].
    pub fn new(locale: &str) -> Texts {
        Texts::read(&[ENGLISH, file(locale)])
    }

    /// Later files go before earlier ones.
    fn read(files: &[&str]) -> Texts {
        let mut texts = HashMap::new();
        for file in files {
            // The files are part of the program, and the tests read each. A
            // broken one would leave its keys to be shown.
            if let Ok(tree) = serde_json::from_str(file) {
                flatten(tree, String::new(), &mut texts);
            }
        }
        Texts { texts }
    }

    /// The text as it is, with its placeholders. A missing key shows up as
    /// itself: visible, but never a crash.
    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        self.texts.get(key).map_or(key, String::as_str)
    }

    /// The text with each `{name}` replaced by the value of that name. Others
    /// stay, and so does everything in the values: a branch may be called
    /// `{name}`.
    pub fn with(&self, key: &str, values: &[(&str, &dyn Display)]) -> String {
        let Some(text) = self.texts.get(key) else { return key.to_owned() };
        let mut filled = String::with_capacity(text.len() + 16);
        let mut rest = text.as_str();
        while let Some((before, after)) = rest.split_once('{') {
            filled.push_str(before);
            let name = after.split_once('}').map_or("", |(name, _)| name);
            match values.iter().find(|(known, _)| *known == name && !name.is_empty()) {
                Some((_, value)) => {
                    // Fails only if the value itself reports an error.
                    let _ = write!(filled, "{value}");
                    rest = after.get(name.len() + 1..).unwrap_or("");
                }
                None => {
                    filled.push('{');
                    rest = after;
                }
            }
        }
        filled.push_str(rest);
        filled
    }

    /// How long ago something was, as `formatTime` in `app/ui/app/app.ts` tells
    /// it. `None` from 30 days on, when the date is shown instead.
    pub fn ago(&self, seconds: i64) -> Option<String> {
        let minutes = seconds.div_euclid(60);
        let (key, n) = match minutes {
            ..1 => return Some(self.get("common.justNow").to_owned()),
            1..60 => ("common.mAgo", minutes),
            60..1440 => ("common.hAgo", minutes / 60),
            _ => ("common.dAgo", minutes / 1440),
        };
        (minutes < 30 * 1440).then(|| self.with(key, &[("n", &n)]))
    }
}

/// Picks between two texts, the first for exactly one. All languages so far
/// need no other forms:
///
/// `one_or_many(n, t("settings.general.syncMinute"), t("settings.general.syncMinutes"))`
pub fn one_or_many<T>(n: u64, one: T, many: T) -> T {
    if n == 1 {
        one
    } else {
        many
    }
}

/// The files are ours and nest four levels.
fn flatten(tree: Value, key: String, texts: &mut HashMap<String, String>) {
    match tree {
        Value::String(text) => {
            texts.insert(key, text);
        }
        Value::Object(tree) => {
            for (name, value) in tree {
                let key = if key.is_empty() { name } else { format!("{key}.{name}") };
                flatten(value, key, texts);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_text_is_english_and_then_its_key() {
        let texts = Texts::read(&[
            r#"{ "a": { "both": "both", "english": "only {n}" } }"#,
            r#"{ "a": { "both": "ambos", "own": "próprio" } }"#,
        ]);
        assert_eq!(texts.get("a.both"), "ambos");
        assert_eq!(texts.get("a.own"), "próprio");
        assert_eq!(texts.get("a.english"), "only {n}");
        assert_eq!(texts.with("a.english", &[("n", &1)]), "only 1");
        assert_eq!(texts.get("a.neither"), "a.neither");
        assert_eq!(texts.with("a.neither {n}", &[("n", &1)]), "a.neither {n}");
        assert_eq!(texts.get("a"), "a");
    }

    #[test]
    fn values_are_not_filled_in_a_second_time() {
        let texts = Texts::read(&[r#"{ "a": "{x}{y} {{x}} {x {no} {} {é} } {x}{" }"#]);
        assert_eq!(
            texts.with("a", &[("x", &"{y}"), ("y", &"{{x}}")]),
            "{y}{{x}} {{y}} {x {no} {} {é} } {y}{"
        );
        assert_eq!(texts.with("a", &[("x", &"{"), ("y", &"x}")]), "{x} {{} {x {no} {} {é} } {{");
        assert_eq!(texts.with("a", &[]), texts.get("a"));
    }

    #[test]
    fn every_language_has_a_file_of_its_own() {
        for (locale, _) in LANGUAGES {
            assert_eq!(*locale == "en", file(locale) == ENGLISH, "{locale}");
            assert!(serde_json::from_str::<Value>(file(locale)).unwrap().is_object());
        }
    }

    #[test]
    fn one_is_not_many() {
        let said = [0, 1, 2, 11, 21, u64::MAX].map(|n| one_or_many(n, "one", "many"));
        assert_eq!(said, ["many", "one", "many", "many", "many", "many"]);
    }

    #[test]
    fn any_time_can_be_told() {
        let texts = Texts::new("en");
        assert_eq!(texts.ago(i64::MIN).as_deref(), Some("just now"));
        assert_eq!(texts.ago(i64::MAX), None);
    }
}
