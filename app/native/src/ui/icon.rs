//! The glyphs of `app/ui/shared/Icon.tsx`. A test compares the two.

use std::borrow::Cow;

use gpui::{
    canvas, prelude::*, px, App, AssetSource, Hsla, Pixels, SharedString, TransformationMatrix, Window,
};

macro_rules! icons {
    ($($name:ident $key:literal $glyph:literal,)*) => {
        /// Thin strokes on a grid of 16 pixels.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum IconName { $($name,)* }

        impl IconName {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            /// Its name on the web page.
            pub fn key(self) -> &'static str {
                match self { $(Self::$name => $key,)* }
            }

            fn glyph(self) -> &'static str {
                match self { $(Self::$name => $glyph,)* }
            }

            pub(crate) fn path(self) -> SharedString {
                match self { $(Self::$name => concat!("icons/", $key, ".svg").into(),)* }
            }
        }
    };
}

#[rustfmt::skip]
icons! {
    Folder "folder" r#"<path d="M2.5 5.5h3.4l1.5 1.7h6.1v5.3h-11z"/>"#,
    Search "search" r#"<circle cx="7" cy="7" r="4.2"/><path d="M10.2 10.2l3.3 3.3"/>"#,
    Star "star" r#"<path d="M8 2.6l1.6 3.4 3.7.5-2.7 2.6.7 3.7-3.3-1.8-3.3 1.8.7-3.7-2.7-2.6 3.7-.5z"/>"#,
    Check "check" r#"<path d="M3.5 8.6l3 3 6-7.2"/>"#,
    Ring "ring" r#"<circle cx="8" cy="8" r="4.6"/>"#,
    Cross "cross" r#"<path d="M4.8 4.8l6.4 6.4"/><path d="M11.2 4.8l-6.4 6.4"/>"#,
    Pulls "pulls" r#"<circle cx="4.5" cy="3.75" r="1.9"/><circle cx="4.5" cy="12.25" r="1.9"/><circle cx="11.5" cy="8" r="1.9"/><path d="M4.5 5.65v4.7"/><path d="M9.6 8H6.9"/><path d="M8.4 6.5L6.9 8l1.5 1.5"/>"#,
    Remote "remote" r#"<circle cx="4.5" cy="4" r="1.7"/><circle cx="4.5" cy="12" r="1.7"/><circle cx="11.5" cy="4" r="1.7"/><path d="M4.5 5.7v4.6"/><path d="M11.5 5.7c0 2.9-2.6 3.9-7 4.1"/>"#,
    Jira "jira" r#"<circle cx="8" cy="8" r="2.2"/><path d="M8 1.8v2.4"/><path d="M8 11.8v2.4"/><path d="M1.8 8h2.4"/><path d="M11.8 8h2.4"/>"#,
    Trello "trello" r#"<rect x="2.5" y="3" width="11" height="10" rx="1.5"/><path d="M6.2 3v10"/><path d="M9.8 3v10"/>"#,
    Commit "commit" r#"<circle cx="8" cy="8" r="2.4"/><path d="M1.8 8h3.8"/><path d="M10.4 8h3.8"/>"#,
    Up "up" r#"<path d="M4 10l4-4 4 4"/>"#,
    Down "down" r#"<path d="M4 6l4 4 4-4"/>"#,
    Right "right" r#"<path d="M6 4l4 4-4 4"/>"#,
    Back "back" r#"<path d="M10 3L5 8l5 5"/>"#,
    Plus "plus" r#"<path d="M8 3v10"/><path d="M3 8h10"/>"#,
    Minus "minus" r#"<path d="M3 8h10"/>"#,
    Branch "branch" r#"<circle cx="4.5" cy="3.75" r="1.7"/><circle cx="4.5" cy="12.25" r="1.7"/><circle cx="11.5" cy="3.75" r="1.7"/><path d="M4.5 5.45v5.1"/><path d="M11.5 5.45c0 3.1-2.9 3.9-7 4.55"/>"#,
    Cloud "cloud" r#"<path d="M4.8 12.3h6.4a2.4 2.4 0 0 0 .35-4.77 3.6 3.6 0 0 0-7-1.2 2.6 2.6 0 0 0 .25 5.97z"/>"#,
    Tag "tag" r#"<path d="M8.5 2.5h5v5l-6 6-5-5 6-6z"/><circle cx="11" cy="5" r="1.2"/>"#,
    Stash "stash" r#"<path d="M2.5 6h11v7h-11z"/><path d="M2.5 6l1.2-2.5h8.6L13.5 6"/><path d="M6.3 9h3.4"/>"#,
    Unstash "unstash" r#"<path d="M2.5 8.5v5h11v-5"/><path d="M8 10.5v-8"/><path d="M5 5.5l3-3 3 3"/>"#,
    Worktree "worktree" r#"<circle cx="8" cy="3.6" r="1.8"/><circle cx="4" cy="12.4" r="1.8"/><circle cx="12" cy="12.4" r="1.8"/><path d="M8 5.4v2.2"/><path d="M4 10.6V9.6c0-1.1 1.8-1.9 4-2"/><path d="M12 10.6V9.6c0-1.1-1.8-1.9-4-2"/>"#,
    Submodule "submodule" r#"<path d="M8 2.6l5 2.7v5.4l-5 2.7-5-2.7V5.3z"/><path d="M3 5.3l5 2.7 5-2.7"/><path d="M8 8v5.4"/>"#,
    Eye "eye" r#"<path d="M1.5 8s2.3-3.5 6.5-3.5S14.5 8 14.5 8s-2.3 3.5-6.5 3.5S1.5 8 1.5 8z"/><circle cx="8" cy="8" r="1.8"/>"#,
    EyeOff "eyeOff" r#"<path d="M1.5 8s2.3-3.5 6.5-3.5S14.5 8 14.5 8s-2.3 3.5-6.5 3.5S1.5 8 1.5 8z"/><path d="M3 13L13 3"/>"#,
    Bell "bell" r#"<path d="M3 11.5c1-.9 1.4-2 1.4-4.3a3.6 3.6 0 0 1 7.2 0c0 2.3.4 3.4 1.4 4.3z"/><path d="M6.7 13.6a1.5 1.5 0 0 0 2.6 0"/>"#,
    More "more" r#"<g stroke-width="2.2"><path d="M4 8h.01"/><path d="M8 8h.01"/><path d="M12 8h.01"/></g>"#,
    Fetch "fetch" r#"<path d="M13 8a5 5 0 1 1-1.5-3.6"/><path d="M12.8 3v2.6h-2.6"/>"#,
    Pull "pull" r#"<path d="M8 2.5v8"/><path d="M4.5 7L8 10.5 11.5 7"/><path d="M2.5 13.5h11"/>"#,
    Push "push" r#"<path d="M8 10.5v-8"/><path d="M4.5 6L8 2.5 11.5 6"/><path d="M2.5 13.5h11"/>"#,
    Terminal "terminal" r#"<path d="M3 4.5l4 3.5-4 3.5"/><path d="M9 12h4"/>"#,
    Focus "focus" r#"<circle cx="8" cy="8" r="3.4"/><path d="M8 1.6v2"/><path d="M8 12.4v2"/><path d="M1.6 8h2"/><path d="M12.4 8h2"/>"#,
    Sliders "sliders" r#"<path d="M2.5 4.5h11"/><circle cx="6" cy="4.5" r="1.7"/><path d="M2.5 8h11"/><circle cx="11" cy="8" r="1.7"/><path d="M2.5 11.5h11"/><circle cx="7.5" cy="11.5" r="1.7"/>"#,
    Pencil "pencil" r#"<path d="M11.3 2.7a1.7 1.7 0 0 1 2.4 2.4L6 12.8l-3.2.9.9-3.2 7.6-7.8z"/><path d="M9.6 4.4l2.4 2.4"/>"#,
    Wrench "wrench" r#"<path d="M13.7 4.3a3.8 3.8 0 0 1-5.1 4.9l-4.5 4.5a1.4 1.4 0 0 1-2-2l4.5-4.5a3.8 3.8 0 0 1 4.9-5.1L9.2 4.4l2.4 2.4 2.1-2.5z"/>"#,
    Sparkle "sparkle" r#"<path d="M7 2.5 8.2 5.8 11.5 7 8.2 8.2 7 11.5 5.8 8.2 2.5 7l3.3-1.2z"/><path d="M12.5 10.5l.5 1.5 1.5.5-1.5.5-.5 1.5-.5-1.5-1.5-.5 1.5-.5z"/>"#,
    Plug "plug" r#"<path d="M5.5 2v3.5"/><path d="M10.5 2v3.5"/><path d="M4 5.5h8v2.8a4 4 0 0 1-8 0V5.5z"/><path d="M8 12.3V14"/>"#,
    Person "person" r#"<circle cx="8" cy="5.2" r="2.6"/><path d="M2.8 13.5c.5-2.8 2.6-4.2 5.2-4.2s4.7 1.4 5.2 4.2"/>"#,
    Bug "bug" r#"<path d="M5 7a3 3 0 0 1 6 0v3.2a3 3 0 0 1-6 0z"/><path d="M6 4.6L4.8 2.8"/><path d="M10 4.6l1.2-1.8"/><path d="M5 8.6H2.2"/><path d="M13.8 8.6H11"/><path d="M5.3 11.4l-2.2 1.7"/><path d="M10.7 11.4l2.2 1.7"/><path d="M8 7v6"/>"#,
    Info "info" r#"<circle cx="8" cy="8" r="5.6"/><path d="M8 7.4v3.6"/><path d="M8 5h.01"/>"#,
    Idea "idea" r#"<path d="M5.8 10.6a4.2 4.2 0 1 1 4.4 0v1.2H5.8z"/><path d="M6.6 14h2.8"/>"#,
    Globe "globe" r#"<circle cx="8" cy="8" r="5.6"/><path d="M2.4 8h11.2"/><path d="M8 2.4c2 1.6 2.6 3.6 2.6 5.6S10 12 8 13.6C6 12 5.4 10 5.4 8S6 4 8 2.4z"/>"#,
    Code "code" r#"<path d="M5.2 4.5L1.8 8l3.4 3.5"/><path d="M10.8 4.5L14.2 8l-3.4 3.5"/><path d="M9.2 3.2L6.8 12.8"/>"#,
    Home "home" r#"<path d="M2.5 7.5L8 3l5.5 4.5"/><path d="M4 6.8v6.2h8V6.8"/>"#,
    Trash "trash" r#"<path d="M3 4.5h10"/><path d="M6.3 4.3V2.8h3.4v1.5"/><path d="M4.3 4.5l.6 8.7h6.2l.6-8.7"/>"#,
    Diff "diff" r#"<path d="M5 2.5v11"/><path d="M2.8 5L5 2.5 7.2 5"/><path d="M11 13.5v-11"/><path d="M8.8 11l2.2 2.5 2.2-2.5"/>"#,
}

/// An icon, 16 pixels wide unless told otherwise. It has no name for screen
/// readers: what it stands in has one.
#[derive(IntoElement)]
pub struct Icon {
    name: IconName,
    size: Pixels,
    colour: Option<Hsla>,
    filled: bool,
}

impl Icon {
    pub fn new(name: IconName) -> Self {
        Self { name, size: px(16.), colour: None, filled: false }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// The star of a favourite. There is no such picture of the others.
    pub fn star(on: bool) -> Self {
        Self { filled: on, ..Self::new(IconName::Star) }
    }

    /// Instead of the colour of the text around it.
    pub fn colour(mut self, colour: Hsla) -> Self {
        self.colour = Some(colour);
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let path = if self.filled { STAR.into() } else { self.name.path() };
        let paint = move |bounds, (), window: &mut Window, cx: &mut App| {
            // Asked for here, because only now it is known whether the mouse
            // is over what the icon stands in.
            let colour = self.colour.unwrap_or_else(|| window.text_style().color);
            let still = TransformationMatrix::unit();
            if let Err(error) = window.paint_svg(bounds, path.clone(), None, still, colour, cx) {
                log::error!("icon {}: {error:#}", self.name.key());
            }
        };
        canvas(|_, _, _| (), paint).flex_none().size(self.size)
    }
}

/// The upper quarter of a ring, which turns in a spinner.
pub(super) const ARC: &str = "icons/arc.svg";
const ARC_PICTURE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12" fill="none" stroke="black" stroke-width="2"><path d="M2.46 2.46A5 5 0 0 1 9.54 2.46"/></svg>"#;

/// A star that is filled, for what is one of the favourites.
pub(super) const STAR: &str = "icons/star-on.svg";

/// GitGud's own picture, as `app/ui/features/overlays/About.tsx` has it.
const LOGO: &str = "icons/logo.svg";
const LOGO_PICTURE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><g fill="none" stroke="black" stroke-width="7"><path d="M64 36v56"/><path d="M64 74c18 0 29-10 31-31"/></g><g fill="black"><circle cx="64" cy="36" r="9"/><circle cx="64" cy="64" r="8"/><circle cx="64" cy="92" r="9"/><circle cx="95" cy="43" r="8"/></g></svg>"#;

#[derive(IntoElement)]
pub(crate) struct Logo;

impl RenderOnce for Logo {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        gpui::svg().path(LOGO).flex_none().size(px(48.)).text_color(crate::theme::tokens(cx).accent)
    }
}

/// The pictures in the program.
pub struct Assets;

fn framed(glyph: &str) -> Vec<u8> {
    let picture = format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" "#,
            r#"stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#
        ),
        glyph
    );
    picture.into_bytes()
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == ARC {
            return Ok(Some(Cow::Borrowed(ARC_PICTURE)));
        }
        if path == LOGO {
            return Ok(Some(Cow::Borrowed(LOGO_PICTURE)));
        }
        if path == STAR {
            let star = IconName::Star.glyph().replace("<path", r#"<path fill="black""#);
            return Ok(Some(Cow::Owned(framed(&star))));
        }
        let name = path.strip_prefix("icons/").and_then(|name| name.strip_suffix(".svg"));
        let icon = name.and_then(|name| IconName::ALL.iter().find(|icon| icon.key() == name));
        Ok(icon.map(|icon| Cow::Owned(framed(icon.glyph()))))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(IconName::ALL.iter().map(|icon| icon.path()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glyphs_are_those_of_the_web_interface() {
        let web = include_str!("../../../ui/shared/Icon.tsx");
        let table = web.split_once("const GLYPHS = {").unwrap().1.split_once("} satisfies").unwrap().0;
        let theirs: Vec<(&str, String)> = table
            .lines()
            .filter_map(|line| line.trim().strip_suffix(',')?.split_once(": "))
            .map(|(name, glyph)| {
                let glyph = glyph.replace("<>", "").replace("</>", "").replace("strokeWidth", "stroke-width");
                (name, glyph)
            })
            .collect();
        let ours: Vec<_> = IconName::ALL.iter().map(|icon| (icon.key(), icon.glyph().to_owned())).collect();
        assert_eq!(ours, theirs);

        let frame = web.split_once("return <svg").unwrap().1;
        for attribute in [
            r#"viewBox="0 0 16 16""#,
            r#"fill="none""#,
            r#"strokeWidth="1.5""#,
            r#"strokeLinecap="round""#,
            r#"strokeLinejoin="round""#,
        ] {
            assert!(frame.contains(attribute), "{attribute}");
        }
    }

    #[test]
    fn every_icon_can_be_loaded_and_nothing_else() {
        for path in Assets.list("").unwrap() {
            let picture = Assets.load(&path).unwrap().unwrap();
            assert!(picture.ends_with(b"</svg>"), "{path}");
        }
        for path in [ARC, STAR, LOGO] {
            assert!(Assets.load(path).unwrap().unwrap().ends_with(b"</svg>"), "{path}");
        }
        assert!(Assets.load("icons/unknown.svg").unwrap().is_none());
        assert!(Assets.load("folder").unwrap().is_none());
    }
}
