//! The pictures of people. Each is asked for once, when somebody saw where it
//! belongs, and then it is there for all repositories.

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, RenderImage, SharedString, Task};
use gud_app::Core;
use image::error::ImageFormatHint;
use image::imageops::FilterType;
use image::{DynamicImage, Frame, ImageDecoder as _, ImageError, ImageFormat, ImageReader, ImageResult};

use crate::app::{settings, AppModel};

/// So many are asked for at the same time.
const AT_ONCE: usize = 6;
/// Before there are more, all are forgotten. Each takes about 6 KB.
const MOST: usize = 2000;
/// So many wait. More were never in one picture of the window.
const MOST_WAITING: usize = 64;
/// Wider or higher is no picture of a person, whatever the server says.
const LARGEST: u32 = 512;
/// Nor may it need more bytes on the way than a few such pictures: those inside
/// of a GIF have sizes of their own.
const MOST_BYTES: u64 = 4 * 4 * LARGEST as u64 * LARGEST as u64;
/// So long nobody is asked again after there was no answer.
const AGAIN: Duration = Duration::from_secs(5 * 60);
/// What is kept is not larger than this: twice what is shown of it.
const KEPT: u32 = 40;

/// Whose picture it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PictureOf {
    /// The author of a commit. Gravatar is asked, if the settings allow it.
    Mail(SharedString),
    /// Where a host keeps the picture of one of its users. Whoever has connected
    /// it asks it for everything else too, so no setting is about this.
    Address(SharedString),
}

impl PictureOf {
    /// Gravatar knows people by their address in this form. None when there is
    /// nobody to ask.
    fn key(self) -> Option<Self> {
        let key = match self {
            Self::Mail(email) => Self::Mail(email.trim().to_lowercase().into()),
            Self::Address(address) => Self::Address(address.trim().to_owned().into()),
        };
        let (Self::Mail(text) | Self::Address(text)) = &key;
        (!text.is_empty()).then_some(key)
    }

    pub(super) fn is_wanted(&self, cx: &App) -> bool {
        matches!(self, Self::Address(_)) || are_wanted(cx)
    }
}

/// What came back.
pub enum Answer {
    Picture(Arc<RenderImage>),
    /// There is none.
    None,
    /// Nobody could be asked, or not well.
    Failed,
}

impl From<Option<Arc<RenderImage>>> for Answer {
    fn from(picture: Option<Arc<RenderImage>>) -> Self {
        picture.map_or(Self::None, Self::Picture)
    }
}

enum State {
    Asked,
    There(Arc<RenderImage>),
    None,
    /// It is asked for again some time later, if somebody sees it then.
    Failed,
}

type Load = Rc<dyn Fn(PictureOf, &mut App) -> Task<Answer>>;

pub struct Pictures {
    load: Load,
    known: HashMap<PictureOf, State>,
    /// The authors in view, last first.
    authors: Vec<PictureOf>,
    /// What else somebody looks at, the newest first.
    waiting: VecDeque<PictureOf>,
    running: usize,
}

struct Shared(Entity<Pictures>);

impl Global for Shared {}

/// From now on there are pictures. Without this nobody is ever asked for one,
/// so tests ask nobody.
pub fn init(core: Core, cx: &mut App) {
    start(
        move |of, cx| {
            let bytes = core.run(move |core| async move {
                match of {
                    PictureOf::Mail(email) => core.avatar(email.into()).await,
                    PictureOf::Address(address) => core.picture(address.into()).await,
                }
            });
            // That there is no answer tells the user nothing new.
            cx.background_executor().spawn(async move {
                match bytes.await {
                    Ok(bytes) => Answer::from(bytes.and_then(|bytes| decode(&bytes).ok())),
                    Err(_) => Answer::Failed,
                }
            })
        },
        cx,
    );
}

/// `load` gets a picture.
pub fn start<T: Into<Answer> + 'static>(
    load: impl Fn(PictureOf, &mut App) -> Task<T> + 'static,
    cx: &mut App,
) {
    let load: Load = Rc::new(move |of, cx| {
        let loaded = load(of, cx);
        cx.spawn(async move |_| loaded.await.into())
    });
    let pictures = cx.new(|_| Pictures {
        load,
        known: HashMap::new(),
        authors: Vec::new(),
        waiting: VecDeque::new(),
        running: 0,
    });
    cx.set_global(Shared(pictures));
}

/// None when nothing may be asked for.
pub fn get(cx: &App) -> Option<Entity<Pictures>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

/// Whether the user wants pictures of authors. Whoever provides them learns
/// whose commits are looked at, so before the settings are read the answer is
/// no.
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
fn decode(bytes: &[u8]) -> ImageResult<Arc<RenderImage>> {
    let unknown = || ImageError::Unsupported(ImageFormatHint::Unknown.into());
    let format = format(bytes).ok_or_else(unknown)?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(LARGEST), Some(LARGEST));
    limits.max_alloc = Some(MOST_BYTES);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let turned = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(turned);
    if image.width().min(image.height()) > KEPT {
        image = image.resize_to_fill(KEPT, KEPT, FilterType::Triangle);
    }
    let mut pixels = image.into_rgba8();
    // GPUI has blue first.
    pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    Ok(Arc::new(RenderImage::new([Frame::new(pixels)])))
}

impl Pictures {
    pub fn picture(&self, of: &PictureOf) -> Option<Arc<RenderImage>> {
        match self.known.get(&of.clone().key()?)? {
            State::There(picture) => Some(picture.clone()),
            State::Asked | State::None | State::Failed => None,
        }
    }

    /// Whether there can be one soon, for whoever waits for it.
    pub(super) fn may_come(&self, of: &PictureOf) -> bool {
        let known = of.clone().key().map(|key| self.known.get(&key));
        matches!(known, Some(None | Some(State::Asked)))
    }

    /// Whether nobody has asked for this one yet.
    pub fn is_new(&self, of: &PictureOf) -> bool {
        of.clone().key().is_some_and(|key| !self.known.contains_key(&key))
    }

    /// Gets the pictures of the authors in a list. Those that still wait from
    /// before are not visible any more.
    pub fn ask_authors(&mut self, emails: impl IntoIterator<Item = SharedString>, cx: &mut Context<Self>) {
        self.authors.clear();
        for key in emails.into_iter().filter_map(|email| PictureOf::Mail(email).key()) {
            if !self.known.contains_key(&key) && !self.authors.contains(&key) {
                self.authors.push(key);
            }
        }
        self.authors.reverse(); // the first is taken from the end
        self.go_on(cx);
    }

    /// No author who is not asked for yet will be.
    pub fn forget_authors(&mut self) {
        self.authors.clear();
    }

    /// Gets the picture of somebody who is looked at.
    pub fn ask(&mut self, of: PictureOf, cx: &mut Context<Self>) {
        let Some(key) = of.key() else { return };
        if !self.known.contains_key(&key) && !self.waiting.contains(&key) {
            self.waiting.push_front(key);
            self.waiting.truncate(MOST_WAITING);
            self.go_on(cx);
        }
    }

    /// The only place where somebody is asked.
    fn go_on(&mut self, cx: &mut Context<Self>) {
        while self.running < AT_ONCE {
            let Some(key) = self.waiting.pop_front().or_else(|| self.authors.pop()) else { return };
            // The settings can have changed while it waited.
            if self.known.contains_key(&key) || !key.is_wanted(cx) {
                continue;
            }
            if self.known.len() >= MOST {
                for (_, state) in self.known.drain() {
                    if let State::There(picture) = state {
                        cx.drop_image(picture, None);
                    }
                }
            }
            self.known.insert(key.clone(), State::Asked);
            self.running += 1;
            let loaded = (self.load)(key.clone(), cx);
            cx.spawn(async move |this, cx| {
                let answer = loaded.await;
                let has_failed = matches!(answer, Answer::Failed);
                let _ = this.update(cx, |this, cx| {
                    this.running -= 1;
                    let state = match answer {
                        Answer::Picture(picture) => State::There(picture),
                        Answer::None => State::None,
                        Answer::Failed => State::Failed,
                    };
                    let is_there = matches!(state, State::There(_));
                    this.known.insert(key.clone(), state);
                    if is_there {
                        cx.notify();
                    }
                    this.go_on(cx);
                });
                if has_failed {
                    cx.background_executor().timer(AGAIN).await;
                    let _ = this.update(cx, |this, _| {
                        if matches!(this.known.get(&key), Some(State::Failed)) {
                            this.known.remove(&key);
                        }
                    });
                }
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
        assert!(decode(b"GIF89a, but not really").is_err());
        assert!(decode(b"<svg xmlns").is_err());
    }

    fn packed(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let blue = image::Rgba([1, 2, 200, 255]);
        let mut image = DynamicImage::from(image::RgbaImage::from_pixel(width, height, blue));
        if format == ImageFormat::Jpeg {
            image = image.into_rgb8().into(); // it knows nothing that shines through
        }
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    /// It was refused for its size and not for something else.
    fn is_too_large(bytes: &[u8]) -> bool {
        matches!(decode(bytes), Err(ImageError::Limits(_)))
    }

    #[test]
    fn a_picture_has_a_size_that_fits() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Gif, ImageFormat::WebP] {
            let image = decode(&packed(40, 30, format)).unwrap();
            let size = image.size(0);
            assert_eq!((size.width.0, size.height.0, image.frame_count()), (40, 30, 1), "{format:?}");
            let pixel = image.as_bytes(0).unwrap().get(..4).unwrap().to_vec();
            assert!(pixel[0] > 190 && pixel[2] < 10 && pixel[3] == 255, "{format:?}: {pixel:?}");
            let large = decode(&packed(LARGEST, LARGEST, format)).unwrap().size(0);
            assert_eq!((large.width.0, large.height.0), (40, 40), "no more is kept than is shown");
            assert!(is_too_large(&packed(LARGEST + 1, 1, format)), "{format:?}");
            assert!(is_too_large(&packed(1, LARGEST + 1, format)), "{format:?}");
        }
        // All of a large one would be 400 MB. Only its beginning is there, so
        // it is refused for what that says.
        let mut large = packed(1, 1, ImageFormat::Gif);
        large[6..10].copy_from_slice(&[0x10, 0x27, 0x10, 0x27]);
        assert!(is_too_large(&large));
    }

    /// It says one pixel, and the first picture of the film 11,000 by 11,000,
    /// which would be 484 MB. It is refused before there is room for them.
    #[test]
    fn a_film_may_not_be_larger_than_it_says() {
        let mut film = packed(1, 1, ImageFormat::Gif);
        assert!(decode(&film).is_ok());
        // Where it is, then its size.
        let first = [0x2c, 0, 0, 0, 0, 1, 0, 1, 0];
        let at = film.windows(first.len()).position(|bytes| bytes == first).unwrap();
        film[at + 5..at + 9].copy_from_slice(&[0xf8, 0x2a, 0xf8, 0x2a]);
        assert!(is_too_large(&film));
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
