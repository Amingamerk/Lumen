//! Turning a downloaded picture into thumbnails.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{ImageReader, Limits};

use super::{ArtError, Size};

/// The widest or tallest picture that is decoded. Covers are at most 1,280.
const MAX_SIDE: u32 = 2_048;
/// What decoding may allocate at most.
const MAX_ALLOC: u64 = 48 * 1024 * 1024;
const QUALITY: u8 = 82;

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

/// Both thumbnails of a picture as JPEG, each cut square from the middle.
pub fn thumbnails(source: &[u8]) -> Result<Vec<(Size, Vec<u8>)>, ArtError> {
    let decode = |error: image::ImageError| ArtError::Decode(error.to_string());
    let _turn = turn_for(source);
    let mut reader = ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .map_err(|error| ArtError::Decode(error.to_string()))?;
    let mut limits = Limits::no_limits();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let picture = reader.decode().map_err(decode)?.to_rgb8();

    let side = picture.width().min(picture.height());
    let square = imageops::crop_imm(
        &picture,
        (picture.width() - side) / 2,
        (picture.height() - side) / 2,
        side,
        side,
    )
    .to_image();
    drop(picture);

    Size::ALL
        .into_iter()
        .map(|size| {
            let scaled = imageops::resize(&square, size.px(), size.px(), FilterType::Lanczos3);
            let mut jpeg = Vec::new();
            JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
                .encode_image(&scaled)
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
}
