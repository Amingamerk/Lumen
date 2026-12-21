//! Turning a downloaded picture into thumbnails.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{GenericImageView, ImageReader, Limits, Rgb, RgbImage};

use super::{ArtError, Size};

/// The widest or tallest picture that is decoded. Covers are at most 1,280.
const MAX_SIDE: u32 = 2_048;
/// What decoding may allocate at most.
const MAX_ALLOC: u64 = 48 * 1024 * 1024;
const QUALITY: u8 = 82;
/// The big picture is looked at closely.
const FULL_QUALITY: u8 = 90;

/// A picture with more pixels than this is decoded alone: a few of the largest
/// at once would take most of Lumen's memory budget.
const LARGE_PIXELS: u64 = 1_000_000;
/// Held while a large picture is decoded.
static LARGE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn large_turn() -> std::sync::MutexGuard<'static, ()> {
    LARGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The turn a picture is decoded in, if it is large enough to need one. Waits
/// for it, so it is called off the async threads.
fn turn_for(source: &[u8]) -> Option<std::sync::MutexGuard<'static, ()>> {
    // Read from the header. A picture that says nothing fails to decode anyway.
    let reader = ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    let pixels = u64::from(width) * u64::from(height);
    (pixels > LARGE_PIXELS).then(large_turn)
}

/// Small thumbnails resize fast with a triangle filter; the big picture keeps
/// a sharper one.
fn filter_for(px: u32) -> FilterType {
    if px <= 300 {
        FilterType::Triangle
    } else {
        FilterType::CatmullRom
    }
}

/// A square picture at the pixels of `size`.
fn scaled(from: &impl GenericImageView<Pixel = Rgb<u8>>, size: Size) -> RgbImage {
    imageops::resize(from, size.px(), size.px(), filter_for(size.px()))
}

/// Decodes a picture within the limits.
fn decoded(source: &[u8]) -> Result<RgbImage, ArtError> {
    let decode = |error: image::ImageError| ArtError::Decode(error.to_string());
    let mut reader = ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .map_err(|error| ArtError::Decode(error.to_string()))?;
    let mut limits = Limits::no_limits();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    // Takes the decoded pixels over, without a copy if they are RGB already.
    Ok(reader.decode().map_err(decode)?.into_rgb8())
}

/// The full size of a picture as JPEG: cut square from the middle, brought down
/// to 800 pixels a side if it is larger and never stretched if it is smaller.
pub fn full(source: &[u8]) -> Result<Vec<u8>, ArtError> {
    let _turn = turn_for(source);
    let picture = decoded(source)?;
    let side = picture.width().min(picture.height());
    let square = imageops::crop_imm(
        &picture,
        (picture.width() - side) / 2,
        (picture.height() - side) / 2,
        side,
        side,
    );
    let target = side.min(Size::Full.px());
    let scaled = if target == side {
        square.to_image()
    } else {
        imageops::resize(&*square, target, target, filter_for(target))
    };
    drop(picture);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, FULL_QUALITY)
        .encode_image(&scaled)
        .map_err(|error| ArtError::Decode(error.to_string()))?;
    Ok(jpeg)
}

/// Both thumbnails of a picture as JPEG, each cut square from the middle.
pub fn thumbnails(source: &[u8]) -> Result<Vec<(Size, Vec<u8>)>, ArtError> {
    let decode = |error: image::ImageError| ArtError::Decode(error.to_string());
    let _turn = turn_for(source);
    let picture = decoded(source)?;

    let side = picture.width().min(picture.height());
    // A view of the middle: nothing is copied to cut it.
    let square = imageops::crop_imm(
        &picture,
        (picture.width() - side) / 2,
        (picture.height() - side) / 2,
        side,
        side,
    );
    let large = scaled(&*square, Size::Large);
    // The small one is made from the large one, which has far fewer pixels,
    // unless the large one had to be stretched from the source.
    let small = if side >= Size::Large.px() {
        drop(picture);
        scaled(&large, Size::Small)
    } else {
        scaled(&*square, Size::Small)
    };

    [(Size::Small, small), (Size::Large, large)]
        .into_iter()
        .map(|(size, thumbnail)| {
            let mut jpeg = Vec::new();
            JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
                .encode_image(&thumbnail)
                .map_err(decode)?;
            Ok((size, jpeg))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    fn png(side: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::new(side, side)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn thumbnails_of(picture: &image::RgbImage) -> Vec<(Size, image::RgbImage)> {
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        thumbnails(&bytes)
            .unwrap()
            .into_iter()
            .map(|(size, jpeg)| (size, image::load_from_memory(&jpeg).unwrap().to_rgb8()))
            .collect()
    }

    #[test]
    fn both_thumbnails_are_the_square_middle_of_the_picture() {
        // Green in the middle square, red outside it: wide, tall, square, and
        // one smaller than both thumbnails.
        for (width, height) in [(900, 600), (600, 900), (600, 600), (48, 32)] {
            let side = width.min(height);
            let picture = image::RgbImage::from_fn(width, height, |x, y| {
                let inside =
                    |at: u32, long: u32| at >= (long - side) / 2 && at < (long - side) / 2 + side;
                if inside(x, width) && inside(y, height) {
                    image::Rgb([0, 200, 0])
                } else {
                    image::Rgb([200, 0, 0])
                }
            });

            let made = thumbnails_of(&picture);

            let sizes: Vec<Size> = made.iter().map(|(size, _)| *size).collect();
            assert_eq!(sizes, Size::THUMBNAILS);
            for (size, thumbnail) in made {
                assert_eq!(thumbnail.dimensions(), (size.px(), size.px()));
                for pixel in thumbnail.pixels() {
                    assert!(
                        pixel[0] < 40 && pixel[1] > 160,
                        "{width}x{height} at {}: {pixel:?}",
                        size.px()
                    );
                }
            }
        }
    }

    fn full_of(width: u32, height: u32) -> image::RgbImage {
        let picture = image::RgbImage::from_pixel(width, height, image::Rgb([0, 200, 0]));
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        image::load_from_memory(&full(&bytes).unwrap())
            .unwrap()
            .to_rgb8()
    }

    #[test]
    fn the_full_size_is_cut_square_and_never_stretched() {
        // Larger than 800: cut square and brought down.
        assert_eq!(full_of(1_200, 900).dimensions(), (800, 800));
        // Smaller than 800: only cut square.
        assert_eq!(full_of(640, 640).dimensions(), (640, 640));
        assert_eq!(full_of(500, 300).dimensions(), (300, 300));
        assert_eq!(full_of(48, 32).dimensions(), (32, 32));
    }

    #[test]
    fn the_full_size_is_the_square_middle_of_the_picture() {
        let picture = image::RgbImage::from_fn(900, 600, |x, _| {
            if (150..750).contains(&x) {
                image::Rgb([0, 200, 0])
            } else {
                image::Rgb([200, 0, 0])
            }
        });
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let made = image::load_from_memory(&full(&bytes).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(made.dimensions(), (600, 600));
        assert!(made.pixels().all(|p| p[0] < 40 && p[1] > 160));
    }

    /// Asks for the turn of a picture on another thread, and says when it came.
    fn asking(source: Vec<u8>) -> mpsc::Receiver<bool> {
        let (done, got) = mpsc::channel();
        std::thread::spawn(move || {
            let turn = turn_for(&source);
            let _ = done.send(turn.is_some());
        });
        got
    }

    #[test]
    fn a_large_picture_waits_for_the_one_being_decoded_and_a_small_one_does_not() {
        let under_way = large_turn();

        let large = asking(png(1_200));
        let small = asking(png(200));

        assert_eq!(small.recv_timeout(Duration::from_secs(20)), Ok(false));
        assert!(large.recv_timeout(Duration::from_millis(500)).is_err());
        drop(under_way);
        assert_eq!(large.recv_timeout(Duration::from_secs(20)), Ok(true));
    }

    #[test]
    fn filter_for_uses_triangle_for_thumbnails_and_catmull_rom_for_full() {
        assert_eq!(filter_for(Size::Small.px()), FilterType::Triangle);
        assert_eq!(filter_for(Size::Large.px()), FilterType::Triangle);
        assert_eq!(filter_for(Size::Full.px()), FilterType::CatmullRom);
    }
}
