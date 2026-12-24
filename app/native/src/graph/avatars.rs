//! The pictures of authors. Each is asked for once, when its author was seen,
//! and then it is there for all repositories.

use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global, RenderImage, Task};
use gud_app::Core;
use image::{DynamicImage, Frame, ImageDecoder as _, ImageFormat, ImageReader};

use crate::app::{settings, AppModel};

/// So many are asked for at the same time.
const AT_ONCE: usize = 6;
/// Before there are more, all are forgotten. Each takes about 6 KB.
const MOST: usize = 2000;
/// Wider or higher is no picture for a commit, whatever the server says.
const LARGEST: u32 = 512;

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
            // No picture is as good as an answer, and tells the user nothing new.
            cx.background_executor().spawn(async move { decode(&bytes.await.ok()??) })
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

/// Whether the user wants pictures. Whoever provides them learns whose commits
/// are looked at, so before the settings are read the answer is no.
pub fn are_wanted(cx: &App) -> bool {
    settings(cx).display.graph_avatars && AppModel::get(cx).read(cx).has_settings()
}

/// What the bytes say themselves. Drawings are not among them: one can hold
/// anything.
fn format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(ImageFormat::WebP),
        _ => None,
    }
}

/// The first picture of those there may be. One that is too large is found out
/// before it is unpacked: that could take any amount of memory.
fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(LARGEST), Some(LARGEST));
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format(bytes)?);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(turned);
    let mut pixels = image.into_rgba8();
    // GPUI has blue first.
    pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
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

    /// Nobody who is not asked yet will be.
    pub fn forget_waiting(&mut self) {
        self.waiting.clear();
    }

    /// The only place where somebody is asked.
    fn go_on(&mut self, cx: &mut Context<Self>) {
        if !are_wanted(cx) {
            return self.forget_waiting();
        }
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
        assert!(decode(b"GIF89a, but not really").is_none());
    }

    fn packed(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let blue = image::Rgba([1, 2, 200, 255]);
        let image = DynamicImage::from(image::RgbaImage::from_pixel(width, height, blue));
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_picture_has_a_size_that_fits() {
        for format in [ImageFormat::Png, ImageFormat::Gif, ImageFormat::WebP] {
            let image = decode(&packed(40, 30, format)).unwrap();
            let size = image.size(0);
            assert_eq!((size.width.0, size.height.0, image.frame_count()), (40, 30, 1), "{format:?}");
            let pixel = image.as_bytes(0).unwrap().get(..4).unwrap().to_vec();
            assert!(pixel[0] > 190 && pixel[2] < 10 && pixel[3] == 255, "{format:?}: {pixel:?}");
            assert!(decode(&packed(LARGEST, LARGEST, format)).is_some());
            assert!(decode(&packed(LARGEST + 1, 1, format)).is_none());
            assert!(decode(&packed(1, LARGEST + 1, format)).is_none());
        }
        // All of a large one would be 400 MB. Only its beginning is there, so
        // it is refused for what that says.
        let mut large = packed(1, 1, ImageFormat::Gif);
        large[6..10].copy_from_slice(&[0x10, 0x27, 0x10, 0x27]);
        assert!(decode(&large).is_none());
    }

    #[test]
    fn only_the_first_picture_of_a_film_is_unpacked() {
        let mut bytes = Vec::new();
        let mut film = image::codecs::gif::GifEncoder::new(&mut bytes);
        for shade in [10, 200, 250] {
            let pixels = image::RgbaImage::from_pixel(20, 20, image::Rgba([shade, shade, shade, 255]));
            film.encode_frame(Frame::new(pixels)).unwrap();
        }
        drop(film);
        let image = decode(&bytes).unwrap();
        assert_eq!(image.frame_count(), 1);
        assert!(image.as_bytes(0).unwrap()[0] < 20);
    }
}
