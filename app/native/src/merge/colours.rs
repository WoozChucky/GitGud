//! The colours of the editor: one for each side and one for the result, in the
//! heads, as a bar at the edge and as a wash behind the lines of a conflict.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::Hsla;
use gud_highlight::{colour, Rgb, Style};
use gud_merge::Side;

use crate::theme::Tokens;

/// Whose lines something is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    Ours,
    Theirs,
    /// Of neither side, or not known.
    Result,
}

impl From<Side> for Whose {
    fn from(side: Side) -> Self {
        match side {
            Side::Ours => Self::Ours,
            Side::Theirs => Self::Theirs,
        }
    }
}

impl Whose {
    pub fn colour(self, tokens: &Tokens) -> Hsla {
        match self {
            Self::Ours => tokens.merge_ours,
            Self::Theirs => tokens.merge_theirs,
            Self::Result => tokens.merge_result,
        }
    }

    /// Behind the lines of a conflict, and stronger for the one that is looked at.
    pub fn wash(self, is_current: bool, tokens: &Tokens) -> Hsla {
        match (self, is_current) {
            (Self::Ours, false) => tokens.wash_ours,
            (Self::Ours, true) => tokens.wash_ours_current,
            (Self::Theirs, false) => tokens.wash_theirs,
            (Self::Theirs, true) => tokens.wash_theirs_current,
            (Self::Result, false) => tokens.wash_result,
            (Self::Result, true) => tokens.wash_result_current,
        }
    }
}

/// How bright what is behind the text is at most, as WCAG counts it.
const BRIGHTEST: f32 = 0.0385;
/// How far text has to be from that.
const CONTRAST: f32 = 4.5;

/// A part of a colour as an amount of light.
fn light(part: f32) -> f32 {
    if part <= 0.040_45 {
        part / 12.92
    } else {
        ((part + 0.055) / 1.055).powf(2.4)
    }
}

/// How bright a colour is, as WCAG counts it. Its parts go from 0 to 1.
fn brightness(colour: [f32; 3]) -> f32 {
    let [red, green, blue] = colour.map(light);
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// The colour of a token of code, nearer to white where it could not be read on
/// the wash of a conflict. In the whole editor, so that a line does not change
/// its colours when it is decided.
pub fn legible(style: Style) -> Hsla {
    thread_local! {
        static KNOWN: RefCell<HashMap<Rgb, Hsla>> = RefCell::default();
    }
    let of = colour(style);
    KNOWN.with_borrow_mut(|known| *known.entry(of).or_insert_with(|| lighter(of)))
}

fn lighter(of: Rgb) -> Hsla {
    let bytes = [of.red, of.green, of.blue].map(|part| f32::from(part) / 255.);
    let steps = (0..=50).map(|step| {
        let white = step as f32 / 50.;
        bytes.map(|part| part + (1. - part) * white)
    });
    let can_be_read = |colour: &[f32; 3]| (brightness(*colour) + 0.05) / (BRIGHTEST + 0.05) >= CONTRAST;
    let [r, g, b] = { steps }.find(can_be_read).unwrap_or([1.; 3]);
    gpui::Rgba { r, g, b, a: 1. }.into()
}

#[cfg(test)]
mod tests {
    use gpui::Rgba;

    use super::*;

    const ALL: [Whose; 3] = [Whose::Ours, Whose::Theirs, Whose::Result];

    fn parts(colour: Hsla) -> [f32; 3] {
        let Rgba { r, g, b, .. } = colour.into();
        [r, g, b]
    }

    fn contrast(one: Hsla, other: Hsla) -> f32 {
        let (one, other) = (brightness(parts(one)), brightness(parts(other)));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    #[test]
    fn text_can_be_read_on_every_wash() {
        let tokens = Tokens::for_test();
        let code = [0x4864AA, 0x608B4E, 0xFF0000, 0xD4D4D4, 0x569CD6].map(|of: u32| {
            let [_, red, green, blue] = of.to_be_bytes();
            lighter(Rgb { red, green, blue })
        });
        for whose in ALL {
            for is_current in [false, true] {
                let behind = tokens.bg.blend(whose.wash(is_current, &tokens));
                assert!(brightness(parts(behind)) <= BRIGHTEST, "{whose:?} {is_current}");
                for text in code.into_iter().chain([tokens.fg, tokens.fg_dim]) {
                    let contrast = contrast(text, behind);
                    assert!(contrast >= CONTRAST, "{text:?} on {whose:?} {is_current}: {contrast}");
                }
                // And it can be seen at all.
                assert!(contrast(behind, tokens.bg) > 1.1, "{whose:?} {is_current}");
            }
            for behind in [tokens.bg, tokens.bg_alt] {
                assert!(contrast(whose.colour(&tokens), behind) >= CONTRAST, "{whose:?} as text");
            }
            assert!(contrast(whose.colour(&tokens), tokens.on_accent) >= CONTRAST, "a tick on {whose:?}");
        }
    }

    /// What somebody sees who lacks one of the three kinds of cones: Machado and
    /// others, "A Physiologically-based Model for Simulation of Color Vision
    /// Deficiency", 2009.
    const SEEN: [[[f32; 3]; 3]; 4] = [
        [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        [
            [0.152_286, 1.052_583, -0.204_868],
            [0.114_503, 0.786_281, 0.099_216],
            [-0.003_882, -0.048_116, 1.051_998],
        ],
        [
            [0.367_322, 0.860_646, -0.227_968],
            [0.280_085, 0.672_501, 0.047_413],
            [-0.011_820, 0.042_940, 0.968_881],
        ],
        [
            [1.255_528, -0.076_749, -0.178_779],
            [-0.078_411, 0.930_809, 0.147_602],
            [0.004_733, 0.691_367, 0.303_900],
        ],
    ];

    /// In the space of colours where a distance says how much two differ.
    fn lab(colour: Hsla, seen: &[[f32; 3]; 3]) -> [f32; 3] {
        let times = |matrix: &[[f32; 3]; 3], with: [f32; 3]| {
            matrix.map(|row| row.iter().zip(with).map(|(a, b)| a * b).sum::<f32>())
        };
        let linear = times(seen, parts(colour).map(light)).map(|part| part.clamp(0., 1.));
        let xyz = [[0.4339, 0.3762, 0.1899], [0.2126, 0.7152, 0.0722], [0.0177, 0.1095, 0.8729]];
        let [x, y, z] = times(&xyz, linear).map(|part| match part {
            part if part > 0.008_856 => part.cbrt(),
            part => 7.787 * part + 16. / 116.,
        });
        [116. * y - 16., 500. * (x - y), 200. * (y - z)]
    }

    #[test]
    fn the_three_differ_also_without_red_and_green() {
        let tokens = Tokens::for_test();
        for seen in &SEEN {
            for (one, other) in [(0, 1), (0, 2), (1, 2)] {
                let of = |at: usize| lab(ALL[at].colour(&tokens), seen);
                let apart = of(one).iter().zip(of(other)).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt();
                assert!(apart > 20., "{:?} and {:?} are {apart} apart", ALL[one], ALL[other]);
            }
        }
    }
}
