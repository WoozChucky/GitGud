//! A changed picture, unpacked to be drawn whole.

use std::io::Cursor;
use std::sync::Arc;

use gpui::RenderImage;
use image::error::ImageFormatHint;
use image::{DynamicImage, Frame, ImageDecoder as _, ImageError, ImageFormat, ImageReader, ImageResult};

/// Wider or higher is not unpacked.
const LARGEST: u32 = 16_384;
/// Nor what needs more memory on the way.
const MOST_BYTES: u64 = 512 * 1024 * 1024;

/// One side of a picture, ready to be drawn.
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    /// Of the file.
    pub bytes: usize,
}

/// What the bytes say themselves. Drawings are not among them.
fn format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(ImageFormat::WebP),
        [b'B', b'M', ..] => Some(ImageFormat::Bmp),
        [0, 0, 1, 0, ..] => Some(ImageFormat::Ico),
        _ => None,
    }
}

/// The first picture of those there may be, at its own size.
pub fn decode(bytes: &[u8]) -> ImageResult<Picture> {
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
    let (width, height) = (image.width(), image.height());
    let mut pixels = image.into_rgba8();
    // GPUI has blue first.
    pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    Ok(Picture { image: Arc::new(RenderImage::new([Frame::new(pixels)])), width, height, bytes: bytes.len() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let image =
            DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255])));
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn pictures_are_unpacked_at_their_size_with_blue_first() {
        for format in [ImageFormat::Png, ImageFormat::Bmp, ImageFormat::Ico] {
            let bytes = encoded(format);
            let picture = decode(&bytes).unwrap();
            assert_eq!((picture.width, picture.height, picture.bytes), (3, 2, bytes.len()), "{format:?}");
            assert_eq!(&picture.image.as_bytes(0).unwrap()[..4], [0, 0, 255, 255]);
        }
    }

    #[test]
    fn anything_else_is_refused() {
        assert!(decode(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_err());
        assert!(decode(&[0x89, b'P', b'N', b'G', 0, 0]).is_err());
    }
}
