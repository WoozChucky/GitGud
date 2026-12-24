//! The pictures of authors. Each is asked for once, when its author was seen,
//! and then it is there for all repositories.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global, Image, ImageFormat, RenderImage, Task};
use gud_app::Core;

/// So many are asked for at the same time.
const AT_ONCE: usize = 6;
/// Before there are more, all are forgotten. Each takes about 6 KB.
const MOST: usize = 2000;
/// Wider or higher is no picture for a commit, whatever the server says.
const LARGEST: i32 = 512;

type Load = Rc<dyn Fn(String, &mut App) -> Task<Option<Arc<RenderImage>>>>;

pub struct Avatars {
    load: Load,
    /// By [`key`]. None while it is on its way, and when there is none.
    known: HashMap<String, Option<Arc<RenderImage>>>,
    waiting: Vec<String>,
    running: usize,
}

struct Shared(Entity<Avatars>);

impl Global for Shared {}

/// Gravatar knows people by their address in this form. None without one.
fn key(email: &str) -> Option<String> {
    let email = email.trim();
    (!email.is_empty()).then(|| email.to_lowercase())
}

/// From now on pictures are shown, if the settings want them. Without this
/// nobody is ever asked for one, so tests ask nobody.
pub fn init(core: Core, cx: &mut App) {
    start(
        move |email, cx| {
            let bytes = core.run(move |core| async move { core.avatar(email).await });
            let renderer = cx.svg_renderer();
            cx.background_executor().spawn(async move {
                // No picture is as good as an answer, and tells the user nothing new.
                let bytes = bytes.await.ok()??;
                let image = Image::from_bytes(format(&bytes)?, bytes).to_image_data(renderer).ok()?;
                let size = image.size(0);
                (size.width.0 <= LARGEST && size.height.0 <= LARGEST).then_some(image)
            })
        },
        cx,
    );
}

/// `load` gets the picture for an address.
pub fn start(load: impl Fn(String, &mut App) -> Task<Option<Arc<RenderImage>>> + 'static, cx: &mut App) {
    let load = Rc::new(load);
    let avatars = cx.new(|_| Avatars { load, known: HashMap::new(), waiting: Vec::new(), running: 0 });
    cx.set_global(Shared(avatars));
}

/// None when nothing may be asked for.
pub fn get(cx: &App) -> Option<Entity<Avatars>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

/// What the bytes say themselves. Drawings are not among them: one can hold
/// anything.
fn format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(ImageFormat::Webp),
        _ => None,
    }
}

impl Avatars {
    pub fn picture(&self, email: &str) -> Option<Arc<RenderImage>> {
        self.known.get(&key(email)?)?.clone()
    }

    /// Whether nobody has asked for this one yet.
    pub fn is_new(&self, email: &str) -> bool {
        key(email).is_some_and(|key| !self.known.contains_key(&key))
    }

    /// Gets the pictures of these authors. Those that still wait from before
    /// are not visible any more.
    pub fn ask<'a>(&mut self, emails: impl IntoIterator<Item = &'a str>, cx: &mut Context<Self>) {
        self.waiting.clear();
        for key in emails.into_iter().filter_map(key) {
            if !self.known.contains_key(&key) && !self.waiting.contains(&key) {
                self.waiting.push(key);
            }
        }
        self.waiting.reverse(); // the first is taken from the end
        self.go_on(cx);
    }

    fn go_on(&mut self, cx: &mut Context<Self>) {
        while self.running < AT_ONCE {
            let Some(key) = self.waiting.pop() else { return };
            if self.known.len() >= MOST {
                for picture in self.known.drain().filter_map(|(_, picture)| picture) {
                    cx.drop_image(picture, None);
                }
            }
            self.known.insert(key.clone(), None);
            self.running += 1;
            let loaded = (self.load)(key.clone(), cx);
            cx.spawn(async move |this, cx| {
                let picture = loaded.await;
                let _ = this.update(cx, |this, cx| {
                    this.running -= 1;
                    if picture.is_some() {
                        this.known.insert(key, picture);
                        cx.notify();
                    }
                    this.go_on(cx);
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_are_decoded() {
        assert_eq!(format(&[0x89, b'P', b'N', b'G', 0]), Some(ImageFormat::Png));
        assert_eq!(format(&[0xff, 0xd8, 0xff, 0xe0]), Some(ImageFormat::Jpeg));
        assert_eq!(format(b"<svg xmlns"), None);
        assert_eq!(format(b"<!DOCTYPE html>"), None);
        assert_eq!(format(b""), None);
    }
}
