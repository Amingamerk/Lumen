//! One color that stands for a picture, for the tinted head of a page. It is
//! taken from the small thumbnail already on disk, never the full picture.

use image::RgbImage;

/// Pixels this dark, this light or this grey say nothing about the picture's
/// color, and would make a dull or glaring gradient on the dark theme.
const DARKEST: u8 = 40;
const LIGHTEST: u8 = 230;
/// The least saturation, out of 255, a pixel needs to count.
const LEAST_SATURATION: u32 = 64;
/// The least share of the picture, in percent, that must count for a color.
const LEAST_SHARE: usize = 10;
/// Hues are counted in this many bands round the color wheel.
const BANDS: usize = 12;

/// The picture's dominant color as `#rrggbb`, or `None` when it has none worth
/// showing (black, white, grey or too little of any hue).
pub fn dominant(jpeg: &[u8]) -> Option<String> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .to_rgb8();
    pick(&picture).map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
}

/// The mean of the hue band that most colored pixels fall in.
fn pick(picture: &RgbImage) -> Option<[u8; 3]> {
    let mut bands = [(0usize, [0u64; 3]); BANDS];
    let mut counted = 0;
    for pixel in picture.pixels() {
        let [r, g, b] = pixel.0;
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        if max < DARKEST || min > LIGHTEST {
            continue;
        }
        let chroma = u32::from(max - min);
        if chroma * 255 < LEAST_SATURATION * u32::from(max) {
            continue;
        }
        let band = &mut bands[band(r, g, b, max, chroma)];
        band.0 += 1;
        for (sum, channel) in band.1.iter_mut().zip([r, g, b]) {
            *sum += u64::from(channel);
        }
        counted += 1;
    }
    let total = picture.pixels().len();
    if counted == 0 || counted * 100 < total * LEAST_SHARE {
        return None;
    }
    let (count, sums) = bands.into_iter().max_by_key(|(count, _)| *count)?;
    let count = count as u64;
    Some(sums.map(|sum| u8::try_from(sum / count).unwrap_or(u8::MAX)))
}

/// Which hue band a colored pixel falls in, by the usual hexcone hue.
fn band(r: u8, g: u8, b: u8, max: u8, chroma: u32) -> usize {
    let (r, g, b, chroma) = (i64::from(r), i64::from(g), i64::from(b), i64::from(chroma));
    // Hue in sixths of the wheel, scaled by `chroma`, from 0 up to 6 * chroma.
    let sixths = if i64::from(max) == r {
        (g - b).rem_euclid(6 * chroma)
    } else if i64::from(max) == g {
        b - r + 2 * chroma
    } else {
        r - g + 4 * chroma
    };
    let band = sixths * BANDS as i64 / (6 * chroma);
    usize::try_from(band).unwrap_or(0).min(BANDS - 1)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::Rgb;

    use super::*;

    fn jpeg(picture: &RgbImage) -> Vec<u8> {
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
            .unwrap();
        bytes
    }

    /// A cover of `main` with a band of `other` across its top quarter.
    fn cover(main: [u8; 3], other: [u8; 3]) -> RgbImage {
        RgbImage::from_fn(64, 64, |_, y| Rgb(if y < 16 { other } else { main }))
    }

    fn rgb(hex: &str) -> [u8; 3] {
        let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
        assert!(hex.starts_with('#') && hex.len() == 7, "{hex}");
        [channel(1), channel(3), channel(5)]
    }

    #[test]
    fn a_mostly_red_cover_gives_a_red() {
        let color = dominant(&jpeg(&cover([200, 30, 40], [240, 240, 240]))).unwrap();
        let [r, g, b] = rgb(&color);
        assert!(r > 150 && g < 70 && b < 70, "{color}");
    }

    #[test]
    fn the_largest_hue_wins_over_a_smaller_one() {
        let color = dominant(&jpeg(&cover([30, 60, 190], [210, 40, 30]))).unwrap();
        let [r, _, b] = rgb(&color);
        assert!(b > 150 && r < 80, "{color}");
    }

    #[test]
    fn grey_black_and_white_covers_give_none() {
        for plain in [[128, 128, 128], [0, 0, 0], [12, 10, 14], [250, 250, 250]] {
            let picture = RgbImage::from_pixel(64, 64, Rgb(plain));
            assert_eq!(dominant(&jpeg(&picture)), None, "{plain:?}");
        }
    }

    #[test]
    fn a_dark_cover_with_a_speck_of_color_gives_none() {
        // Under a tenth of the picture is colored.
        let picture = RgbImage::from_fn(64, 64, |x, y| {
            Rgb(if x < 8 && y < 8 {
                [220, 30, 30]
            } else {
                [5, 5, 5]
            })
        });
        assert_eq!(dominant(&jpeg(&picture)), None);
    }

    #[test]
    fn what_is_not_a_jpeg_gives_none() {
        assert_eq!(dominant(b"not a picture"), None);
    }

    #[test]
    fn hues_fall_in_their_bands() {
        let of = |[r, g, b]: [u8; 3]| {
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            band(r, g, b, max, u32::from(max - min))
        };
        assert_eq!(of([255, 0, 0]), 0);
        assert_eq!(
            of([255, 0, 10]),
            BANDS - 1,
            "just below red, round the wheel"
        );
        assert_eq!(of([0, 255, 0]), BANDS / 3);
        assert_eq!(of([0, 0, 255]), 2 * BANDS / 3);
    }
}
