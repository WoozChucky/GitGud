//! Every colour, size and radius of the interface: those of
//! `app/ui/styles/tokens.css`. A test compares the two, in both directions.

use std::sync::Arc;

use gpui::{point, px, rgb, App, BoxShadow, Font, FontWeight, Global, Hsla, Pixels, Rgba};

/// Part of `a` in the mix of two colours, as CSS mixes them in sRGB.
fn mix(a: u32, b: u32, part: f32) -> Rgba {
    let (a, b) = (rgb(a), rgb(b));
    let one = |a: f32, b: f32| a * part + b * (1. - part);
    Rgba { r: one(a.r, b.r), g: one(a.g, b.g), b: one(a.b, b.b), a: 1. }
}

fn wash(colour: u32, alpha: f32) -> Rgba {
    Rgba { a: alpha, ..rgb(colour) }
}

macro_rules! tokens {
    ($($(#[$note:meta])* $field:ident: $kind:ident = $name:literal, $value:expr;)*) => {
        /// The look of GitGud. Fields are named as the CSS variables are, with
        /// their whole word where that is short for one.
        pub struct Tokens {
            $($(#[$note])* pub $field: $kind,)*
        }

        impl Tokens {
            fn new() -> Self {
                Self { $($field: $value.into(),)* }
            }

            #[cfg(test)]
            pub fn for_test() -> Self {
                Self::new()
            }

            /// Each value with the name of its CSS variable.
            #[cfg(test)]
            fn named(&self) -> Vec<(&'static str, tests::Value)> {
                vec![$(($name, self.$field.clone().into()),)*]
            }
        }
    };
}

tokens! {
    // From the back to the front.
    /// The graph, diffs, and whatever has nothing on it.
    bg: Hsla = "bg", rgb(0x1c1e23);
    /// Fields, and code on panels.
    bg_input: Hsla = "bg-input", rgb(0x202227);
    /// Sidebar, dialogs, menus.
    bg_alt: Hsla = "bg-alt", rgb(0x282a31);
    /// Top bar and status bar.
    bg_chrome: Hsla = "bg-chrome", rgb(0x2b2d34);
    /// Scrollbars and counts.
    bg_raised: Hsla = "bg-raised", rgb(0x34373f);

    fg: Hsla = "fg", rgb(0xe8eaec);
    fg_dim: Hsla = "fg-dim", rgb(0x9aa0aa);
    /// Placeholders and captions.
    fg_faint: Hsla = "fg-faint", rgb(0x6d7380);
    fg_soft: Hsla = "fg-soft", rgb(0xc7c8ca);
    /// Text on `accent`.
    on_accent: Hsla = "on-accent", rgb(0x0f2320);
    border: Hsla = "border", rgb(0x34373f);

    // One hue for each meaning.
    accent: Hsla = "accent", rgb(0x45c4b0);
    green: Hsla = "green", rgb(0x7eca93);
    green_bright: Hsla = "green-bright", rgb(0x4ade80);
    red: Hsla = "red", rgb(0xe06c75);
    blue: Hsla = "blue", rgb(0x61afef);
    sky: Hsla = "sky", rgb(0x7dd3fc);
    violet: Hsla = "violet", rgb(0xa78bfa);
    amber: Hsla = "amber", rgb(0xe5c07b);
    orange: Hsla = "orange", rgb(0xd19a66);
    yellow: Hsla = "yellow", rgb(0xfbbf24);
    purple: Hsla = "purple", rgb(0xc678dd);

    line_add: Hsla = "line-add", wash(0x4ade80, 0.35);
    line_danger: Hsla = "line-danger", wash(0xf87171, 0.35);
    line_yellow: Hsla = "line-yellow", wash(0xfbbf24, 0.35);
    line_sky: Hsla = "line-sky", wash(0x7dd3fc, 0.35);
    line_violet: Hsla = "line-violet", wash(0xa78bfa, 0.35);

    wash_row: Hsla = "wash-row", wash(0x45c4b0, 0.06);
    wash_active: Hsla = "wash-active", wash(0x45c4b0, 0.1);
    /// The row of the branch that is checked out.
    wash_current: Hsla = "wash-current", wash(0x7eca93, 0.2);
    accent_line: Hsla = "accent-line", wash(0x45c4b0, 0.4);
    /// Selected text.
    accent_selection: Hsla = "accent-selection", wash(0x45c4b0, 0.35);

    wash_selected: Hsla = "wash-selected", wash(0x4d88ff, 0.18);
    wash_hunk: Hsla = "wash-hunk", wash(0x61afef, 0.08);
    line_drop: Hsla = "line-drop", wash(0x61afef, 0.7);

    wash_diff_add: Hsla = "wash-diff-add", wash(0x7eca93, 0.1);
    wash_diff_del: Hsla = "wash-diff-del", wash(0xe06c75, 0.1);

    wash_white: Hsla = "wash-white", wash(0xffffff, 0.05);
    wash_white_strong: Hsla = "wash-white-strong", wash(0xffffff, 0.09);
    /// Between a dialog and what is behind it.
    scrim: Hsla = "scrim", wash(0x000000, 0.55);
    shadow_menu: Shadow = "shadow-menu", Shadow { down: 8., blur: 24., alpha: 0.45 };

    btn_bg: Hsla = "btn-bg", mix(0x34373f, 0x282a31, 0.45);
    btn_bg_hover: Hsla = "btn-bg-hover", mix(0x34373f, 0x282a31, 0.7);
    btn_bg_active: Hsla = "btn-bg-active", mix(0x34373f, 0x282a31, 0.3);
    btn_success_bg: Hsla = "btn-success-bg", rgb(0x303836);
    btn_success_border: Hsla = "btn-success-border", rgb(0x3f5340);
    btn_success_bg_hover: Hsla = "btn-success-bg-hover", rgb(0x3a4441);

    lane_1: Hsla = "lane-1", rgb(0x45c4b0);
    lane_2: Hsla = "lane-2", rgb(0x61afef);
    lane_3: Hsla = "lane-3", rgb(0xe5c07b);
    lane_4: Hsla = "lane-4", rgb(0xc678dd);
    lane_5: Hsla = "lane-5", rgb(0xe06c75);
    lane_6: Hsla = "lane-6", rgb(0x7eca93);
    lane_7: Hsla = "lane-7", rgb(0xd19a66);

    // Solving a conflict: one colour for each side and one for the result, which also
    // differ for people who do not see red and green. Text can be read on the washes,
    // see `merge/colours.rs`.
    merge_ours: Hsla = "merge-ours", rgb(0x4fa8ff);
    merge_theirs: Hsla = "merge-theirs", rgb(0xe5c07b);
    merge_result: Hsla = "merge-result", rgb(0xe06cb0);
    wash_ours: Hsla = "wash-ours", wash(0x4fa8ff, 0.11);
    wash_theirs: Hsla = "wash-theirs", wash(0xe5c07b, 0.1);
    wash_result: Hsla = "wash-result", wash(0xe06cb0, 0.12);
    /// Those of the conflict that is looked at.
    wash_ours_current: Hsla = "wash-ours-current", wash(0x4fa8ff, 0.18);
    wash_theirs_current: Hsla = "wash-theirs-current", wash(0xe5c07b, 0.15);
    wash_result_current: Hsla = "wash-result-current", wash(0xe06cb0, 0.21);

    ref_chip: Hsla = "ref-chip", rgb(0x1a3f4a);
    ref_chip_active: Hsla = "ref-chip-active", rgb(0x195f71);

    font_ui: Font = "font-ui", gpui::font("Segoe UI");
    font_mono: Font = "font-mono", gpui::font("Consolas");
    text_xs: Pixels = "fs-xs", px(10.);
    text_sm: Pixels = "fs-sm", px(11.);
    text_md: Pixels = "fs-md", px(12.);
    /// Whatever says nothing else.
    text_lg: Pixels = "fs-lg", px(13.);
    text_xl: Pixels = "fs-xl", px(15.);
    /// Segoe UI has no 500; the browser and DirectWrite both take 600 for it.
    medium: FontWeight = "fw-medium", FontWeight::MEDIUM;
    semibold: FontWeight = "fw-semibold", FontWeight::SEMIBOLD;

    radius_xs: Pixels = "radius-xs", px(3.);
    radius_sm: Pixels = "radius-sm", px(4.);
    radius_md: Pixels = "radius-md", px(6.);
    radius_lg: Pixels = "radius-lg", px(8.);
    radius_pill: Pixels = "radius-pill", px(999.);
}

/// The height of a line of Segoe UI and of Consolas in relation to the size of
/// the text, which is what `line-height: normal` means on the web page. GPUI
/// would use 1.618 for all fonts.
pub const LINE: f32 = 1.33;
pub const LINE_MONO: f32 = 1.171;

/// A black shadow as CSS writes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    down: f32,
    blur: f32,
    alpha: f32,
}

impl Shadow {
    /// What GPUI calls the blur is the deviation of the curve. In CSS that is
    /// half of it.
    pub fn boxes(self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: gpui::black().opacity(self.alpha),
            offset: point(px(0.), px(self.down)),
            blur_radius: px(self.blur / 2.),
            spread_radius: px(0.),
            inset: false,
        }]
    }
}

impl Tokens {
    /// The colour of a lane of the graph, counted from zero.
    pub fn lane(&self, lane: usize) -> Hsla {
        match lane % 7 {
            0 => self.lane_1,
            1 => self.lane_2,
            2 => self.lane_3,
            3 => self.lane_4,
            4 => self.lane_5,
            5 => self.lane_6,
            _ => self.lane_7,
        }
    }

    /// `btn-primary` under the mouse, which has no variable of its own.
    pub fn accent_hover(&self) -> Hsla {
        mix(0x45c4b0, 0xffffff, 0.88).into()
    }
}

struct Theme(Arc<Tokens>);

impl Global for Theme {}

/// Before anything is drawn.
pub fn init(cx: &mut App) {
    cx.set_global(Theme(Arc::new(Tokens::new())));
}

/// The tokens, free of the borrow they come from.
pub fn tokens(cx: &App) -> Arc<Tokens> {
    cx.global::<Theme>().0.clone()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    pub enum Value {
        Colour([f32; 4]),
        Length(f32),
        Weight(f32),
        Family(String),
        Shadow(Shadow),
    }

    impl From<Hsla> for Value {
        fn from(colour: Hsla) -> Self {
            let Rgba { r, g, b, a } = colour.into();
            Self::Colour([r * 255., g * 255., b * 255., a])
        }
    }
    impl From<Pixels> for Value {
        fn from(length: Pixels) -> Self {
            Self::Length(length.into())
        }
    }
    impl From<FontWeight> for Value {
        fn from(weight: FontWeight) -> Self {
            Self::Weight(weight.0)
        }
    }
    impl From<Shadow> for Value {
        fn from(shadow: Shadow) -> Self {
            Self::Shadow(shadow)
        }
    }
    impl From<Font> for Value {
        fn from(font: Font) -> Self {
            Self::Family(font.family.to_string())
        }
    }

    fn css() -> BTreeMap<String, String> {
        let text = include_str!("../../ui/styles/tokens.css");
        let mut without = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once("/*") {
            without.push_str(before);
            rest = after.split_once("*/").unwrap().1;
        }
        without.push_str(rest);
        let body = without.split_once('{').unwrap().1.rsplit_once('}').unwrap().0;
        body.split(';')
            .filter_map(|line| line.trim().strip_prefix("--")?.split_once(':'))
            .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
            .collect()
    }

    /// The numbers in the brackets of `name(…)`.
    fn numbers(text: &str, name: &str) -> Option<Vec<f32>> {
        let inside = text.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')?;
        inside.split(',').map(|number| number.trim().parse().ok()).collect()
    }

    fn colour(all: &BTreeMap<String, String>, text: &str) -> Option<[f32; 4]> {
        let text = text.trim();
        if let Some(name) = text.strip_prefix("var(--") {
            return colour(all, &all[name.strip_suffix(')')?]);
        }
        if let Some(hex) = text.strip_prefix('#') {
            assert_eq!(hex.len(), 6, "{text}");
            let one = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap() as f32;
            return Some([one(0), one(2), one(4), 1.]);
        }
        if let Some(rgb) = numbers(text, "rgb") {
            return Some([rgb[0], rgb[1], rgb[2], 1.]);
        }
        if let Some(rgba) = numbers(text, "rgba") {
            return rgba.try_into().ok();
        }
        let parts = text.strip_prefix("color-mix(in srgb,")?.strip_suffix(')')?;
        let (a, b) = parts.split_once(',')?;
        let part = |text: &str| {
            let (name, percent) = text.trim().rsplit_once(' ')?;
            Some((colour(all, name)?, percent.strip_suffix('%')?.parse::<f32>().ok()? / 100.))
        };
        let ((a, of_a), (b, of_b)) = (part(a)?, part(b)?);
        assert_eq!(of_a + of_b, 1.);
        Some(std::array::from_fn(|at| a[at] * of_a + b[at] * of_b))
    }

    fn value(all: &BTreeMap<String, String>, name: &str) -> Value {
        let text = all[name].as_str();
        if let Some(colour) = colour(all, text) {
            return Value::Colour(colour);
        }
        if let Some(length) = text.strip_suffix("px").and_then(|number| number.parse().ok()) {
            return Value::Length(length);
        }
        if let Ok(weight) = text.parse() {
            return Value::Weight(weight);
        }
        if name.starts_with("font-") {
            return Value::Family(text.split(',').next().unwrap().trim_matches('"').to_owned());
        }
        let (lengths, colour) = text.split_once(" rgba(").unwrap_or_else(|| panic!("{name}: {text}"));
        let lengths: Vec<f32> =
            lengths.split(' ').map(|text| text.trim_end_matches("px").parse().unwrap()).collect();
        let alpha = colour.strip_prefix("0, 0, 0, ").unwrap().strip_suffix(')').unwrap().parse().unwrap();
        assert_eq!((lengths.len(), lengths[0]), (3, 0.));
        Value::Shadow(Shadow { down: lengths[1], blur: lengths[2], alpha })
    }

    /// Not values of an element: the width between the letters of captions,
    /// which `ui::caps` draws, and fades, which the native interface has none
    /// of.
    const LEFT_OUT: [&str; 2] = ["ls-caps", "transition-fast"];

    /// Of the editor for conflicts, which the web interface does not have.
    const ONLY_HERE: [&str; 9] = [
        "merge-ours",
        "merge-theirs",
        "merge-result",
        "wash-ours",
        "wash-theirs",
        "wash-result",
        "wash-ours-current",
        "wash-theirs-current",
        "wash-result-current",
    ];

    #[test]
    fn every_value_is_that_of_the_web_interface() {
        let css = css();
        let mut ours = Tokens::new().named();
        ours.retain(|(name, _)| !ONLY_HERE.contains(name));
        let names: std::collections::BTreeSet<_> = ours.iter().map(|(name, _)| *name).collect();
        let theirs = css.keys().map(String::as_str).filter(|name| !LEFT_OUT.contains(name)).collect();
        assert_eq!(names, theirs);
        assert_eq!(names.len(), ours.len(), "a name is there twice");

        for (name, ours) in ours {
            let theirs = value(&css, name);
            let same = match (&ours, &theirs) {
                (Value::Colour(a), Value::Colour(b)) => a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01),
                _ => ours == theirs,
            };
            assert!(same, "{name}: {ours:?} is not {theirs:?}");
        }
        assert_eq!(css["ls-caps"], "0.06em");
    }

    #[test]
    fn a_blur_is_half_of_what_css_says() {
        let shadow = Tokens::new().shadow_menu.boxes();
        assert_eq!(shadow[0].blur_radius, px(12.));
        assert_eq!(shadow[0].offset, point(px(0.), px(8.)));
        assert_eq!(shadow[0].color.a, 0.45);
    }

    #[test]
    fn lanes_start_again_after_the_last() {
        let tokens = Tokens::new();
        assert_eq!(tokens.lane(0), tokens.accent);
        assert_eq!(tokens.lane(6), tokens.orange);
        assert_eq!(tokens.lane(7), tokens.accent);
    }
}
