use gpui::{div, img, prelude::*, px, App, ObjectFit, SharedString, Task, Window};

use super::pictures::{self, PictureOf};
use crate::theme::tokens;

/// The picture of somebody. Until it is there, and when there is none, it is
/// the first letter of the name.
#[derive(IntoElement)]
pub struct Avatar {
    of: PictureOf,
    letter: SharedString,
    size: f32,
    accent: bool,
}

/// Waits for a picture, and is told about that one only.
struct Waiting {
    _change: Option<gpui::Subscription>,
    _ask: Task<()>,
}

impl Avatar {
    pub fn new(of: PictureOf, name: &str, size: f32) -> Self {
        let letter = name.trim().chars().next().unwrap_or('?');
        Self { of, letter: letter.to_uppercase().collect::<String>().into(), size, accent: false }
    }

    /// The letter has the colours of a label in the history.
    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }

    /// Of a user of a host, who may have none.
    pub fn of_user(user: &gud_integrations::UserRef, size: f32) -> Self {
        Self::new(PictureOf::Address(user.avatar_url.clone().unwrap_or_default().into()), &user.login, size)
    }
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = tokens(cx);
        let pictures = pictures::get(cx).filter(|_| self.of.is_wanted(cx));
        let picture = pictures.and_then(|pictures| {
            let known = pictures.read(cx);
            if let Some(picture) = known.picture(&self.of) {
                return Some(picture);
            }
            if known.may_come(&self.of) {
                let (id, of) = (SharedString::from(format!("avatar {:?}", self.of)), self.of.clone());
                window.use_keyed_state(id, cx, move |_, cx| {
                    let wanted = of.clone();
                    let change = cx.observe(&pictures, move |_: &mut Waiting, pictures, cx| {
                        if pictures.read(cx).picture(&wanted).is_some() {
                            cx.notify();
                        }
                    });
                    // Not while something is drawn.
                    let ask = cx.spawn(async move |_, cx| {
                        cx.update(|cx| pictures.update(cx, |pictures, cx| pictures.ask(of, cx)));
                    });
                    Waiting { _change: Some(change), _ask: ask }
                });
            }
            None
        });
        let size = px(self.size);
        let (ground, ink, letter) = match self.accent {
            true => (tokens.ref_chip, tokens.accent, 0.4),
            false => (tokens.bg_raised, tokens.fg_dim, 0.55),
        };
        div()
            .flex_none()
            .size(size)
            .rounded_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .map(|this| match picture {
                Some(picture) => {
                    this.child(img(picture).size(size).rounded_full().object_fit(ObjectFit::Cover))
                }
                None => this
                    .bg(ground)
                    .text_color(ink)
                    .text_size(px((self.size * letter).round()))
                    .font_weight(tokens.semibold)
                    .child(self.letter),
            })
    }
}
