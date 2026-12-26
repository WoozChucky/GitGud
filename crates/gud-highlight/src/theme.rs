//! The colours: Monaco's `vs-dark`, to which GitGud's own theme adds only a
//! background.
//!
//! Resolving names follows `editor/common/languages/supports/tokenization.js`
//! of Monaco (MIT, Copyright (c) Microsoft Corporation).

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

/// How a token looks: an entry in the list of looks the theme has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style(u8);

impl Style {
    /// Text without a colour of its own.
    pub const PLAIN: Style = Style(0);

    pub fn bold(self) -> bool {
        look(self).bold
    }

    pub fn italic(self) -> bool {
        look(self).italic
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// The colour of the text.
pub fn colour(style: Style) -> Rgb {
    look(style).colour
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    colour: Rgb,
    bold: bool,
    italic: bool,
}

#[derive(Deserialize)]
struct Rule {
    token: String,
    foreground: Option<String>,
    #[serde(rename = "fontStyle")]
    font: Option<String>,
}

struct Theme {
    looks: Vec<Look>,
    /// Every name a rule has, and each beginning of it up to a dot.
    names: HashMap<String, Style>,
}

fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        // Part of the program, and read by the tests.
        Theme::new(serde_json::from_str(include_str!("../grammars/theme.json")).unwrap_or_default())
    })
}

fn look(style: Style) -> Look {
    let looks = &theme().looks;
    // The first is always there; the default is only for the compiler.
    let plain = Look { colour: Rgb { red: 0xD4, green: 0xD4, blue: 0xD4 }, bold: false, italic: false };
    looks.get(usize::from(style.0)).or(looks.first()).copied().unwrap_or(plain)
}

impl Theme {
    fn new(mut rules: Vec<Rule>) -> Theme {
        rules.sort_by(|a, b| a.token.cmp(&b.token)); // stable: of equal names the last one counts
        let black = Look { colour: Rgb { red: 0, green: 0, blue: 0 }, bold: false, italic: false };
        let mut theme = Theme { looks: vec![black], names: HashMap::new() };
        for rule in rules {
            if rule.token.is_empty() {
                let look = rule.apply(black);
                theme.looks = vec![look];
                continue;
            }
            // What is not there yet starts out like the name above it.
            let ends = rule.token.match_indices('.').map(|(at, _)| at).chain([rule.token.len()]);
            let mut style = Style::PLAIN;
            for name in ends.filter_map(|end| rule.token.get(..end)) {
                style = *theme.names.entry(name.to_string()).or_insert(style);
            }
            let look = rule.apply(theme.looks.get(usize::from(style.0)).copied().unwrap_or(black));
            let style = theme.style(look);
            theme.names.insert(rule.token, style);
        }
        theme
    }

    fn style(&mut self, look: Look) -> Style {
        let at = self.looks.iter().position(|&other| other == look).unwrap_or_else(|| {
            self.looks.push(look);
            self.looks.len() - 1
        });
        Style(u8::try_from(at).unwrap_or(0))
    }
}

impl Rule {
    fn apply(&self, mut look: Look) -> Look {
        if let Some(colour) = self.foreground.as_deref().and_then(|text| u32::from_str_radix(text, 16).ok()) {
            let [_, red, green, blue] = colour.to_be_bytes();
            look.colour = Rgb { red, green, blue };
        }
        if let Some(font) = &self.font {
            look.bold = font.split(' ').any(|word| word == "bold");
            look.italic = font.split(' ').any(|word| word == "italic");
        }
        look
    }
}

/// The style of a token by its name, such as `keyword.flow.js`: that of the
/// longest beginning the theme has a rule for.
pub(crate) fn style_of(name: &str) -> Style {
    let names = &theme().names;
    let mut name = name;
    loop {
        if let Some(&style) = names.get(name) {
            return style;
        }
        match name.rfind('.').and_then(|dot| name.get(..dot)) {
            Some(shorter) => name = shorter,
            None => return Style::PLAIN,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(name: &str) -> String {
        let Rgb { red, green, blue } = colour(style_of(name));
        format!("{red:02x}{green:02x}{blue:02x}")
    }

    #[test]
    fn the_longest_beginning_counts() {
        assert_eq!(hex(""), "d4d4d4");
        assert_eq!(hex("nothing.known"), "d4d4d4");
        assert_eq!(hex("keyword"), "569cd6");
        assert_eq!(hex("keyword.flow.js"), "c586c0");
        assert_eq!(hex("keyword.flow.scss"), "569cd6");
        assert_eq!(hex("keywords"), "d4d4d4");
        assert_eq!(hex("attribute.value.number"), "ce9178");
        assert_eq!(hex("attribute.value.number.css"), "b5cea8");
        assert_eq!(hex("tag.id"), "569cd6");
        assert!(style_of("strong.md").bold() && !style_of("strong.md").italic());
        assert!(style_of("emphasis.md").italic());
        assert!(style_of("metatag.php").bold());
        assert_eq!(hex("metatag.php"), "dd6a6f");
        assert_eq!(style_of("identifier.rust"), Style::PLAIN);
    }
}
