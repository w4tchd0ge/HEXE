//! The `image` renderer (R3): raster images (PNG, JPEG, GIF first frame,
//! WebP, BMP, ICO) decoded to RGBA with the pure-Rust decoders of the
//! `image` crate.
//!
//! # Caps (decompression bombs)
//!
//! A 50-byte PNG can claim 65 535 × 65 535 pixels. Before anything is
//! decoded the header's dimensions are checked against [`MAX_DIMENSION`]
//! and [`MAX_PIXELS`], and the decoder runs under `image::Limits` with
//! [`MAX_DECODE_ALLOC`], so no input makes it allocate past that. Input is
//! at most [`MAX_INPUT_BYTES`]. The decoded image is then scaled down to
//! fit [`MAX_OUTPUT_SIDE`] (what the cache keeps; the TUI scales it again
//! to the pane). All of it runs on tokio's blocking pool.
//!
//! The decoders are pure Rust and are fuzzed by a proptest in this module:
//! a panic would take the whole app down (the panic hook restores the
//! terminal and quits), so "never panics on any input" is a tested
//! property, not a hope.

use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{ImageFormat, ImageReader};
use tokio_util::sync::CancellationToken;

use super::{
    Availability, Category, Limits, PixelPage, RenderEnv, RenderError, RenderFuture, RenderInput,
    RenderOutput, Renderer,
};

/// Id of the raster image renderer.
pub const IMAGE_ID: &str = "image";

/// Largest encoded image decoded, bytes (the `[render.limits]` image cap
/// is at most this too).
pub const MAX_INPUT_BYTES: usize = 32 * 1024 * 1024;

/// Widest or tallest image decoded, pixels.
pub const MAX_DIMENSION: u32 = 16_384;

/// Most pixels an image may have (16 Mpx: 64 MiB as RGBA).
pub const MAX_PIXELS: u64 = 16 * 1024 * 1024;

/// Most bytes a decoder may allocate for one image.
pub const MAX_DECODE_ALLOC: u64 = 192 * 1024 * 1024;

/// Longest side of the pixels a render keeps (larger images are scaled
/// down to fit; the footer still shows their own size).
pub const MAX_OUTPUT_SIDE: u32 = 2048;

/// Process-wide ids for [`PixelPage::id`].
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A fresh [`PixelPage::id`].
pub fn next_pixel_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Why an image could not be decoded (one line, safe to show).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    /// Not a format this build decodes.
    #[error("not a supported image format")]
    Unsupported,
    /// Over [`MAX_INPUT_BYTES`].
    #[error("image is over the {} MiB decode limit", MAX_INPUT_BYTES / (1024 * 1024))]
    TooLarge,
    /// The header claims more pixels than the caps allow.
    #[error("image is {width} × {height} px, over the render limit ({} px a side, {} Mpx)", MAX_DIMENSION, MAX_PIXELS / (1024 * 1024))]
    TooManyPixels {
        /// Claimed width.
        width: u32,
        /// Claimed height.
        height: u32,
    },
    /// Decoding would allocate past [`MAX_DECODE_ALLOC`].
    #[error("image needs more memory than the render limit")]
    OverMemory,
    /// The header says zero pixels.
    #[error("image has no pixels")]
    Empty,
    /// The decoder failed (corrupt or truncated data).
    #[error("image is corrupt or cut short: {0}")]
    Corrupt(String),
}

/// The formats the `image` renderer decodes, with their display names.
const FORMATS: [(ImageFormat, &str); 6] = [
    (ImageFormat::Png, "PNG"),
    (ImageFormat::Jpeg, "JPEG"),
    (ImageFormat::Gif, "GIF"),
    (ImageFormat::WebP, "WebP"),
    (ImageFormat::Bmp, "BMP"),
    (ImageFormat::Ico, "ICO"),
];

/// The display name of `bytes`' format, if this build decodes it.
pub fn format_of(bytes: &[u8]) -> Option<(ImageFormat, &'static str)> {
    let f = image::guess_format(bytes).ok()?;
    FORMATS.iter().copied().find(|(g, _)| *g == f)
}

fn limits() -> image::Limits {
    let mut l = image::Limits::default();
    l.max_image_width = Some(MAX_DIMENSION);
    l.max_image_height = Some(MAX_DIMENSION);
    l.max_alloc = Some(MAX_DECODE_ALLOC);
    l
}

/// Checks `width × height` against the caps.
pub fn check_size(width: u32, height: u32) -> Result<(), ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::Empty);
    }
    if width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(ImageError::TooManyPixels { width, height });
    }
    Ok(())
}

/// The header's `(width, height)` of an image in `format`, within the caps.
pub fn probe(bytes: &[u8], format: ImageFormat) -> Result<(u32, u32), ImageError> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    // Only the allocation cap here: the size caps are checked below, so
    // an oversized header gets the error that names its size.
    let mut header = image::Limits::default();
    header.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(header);
    let (w, h) = reader.into_dimensions().map_err(map_err)?;
    check_size(w, h)?;
    Ok((w, h))
}

fn map_err(e: image::ImageError) -> ImageError {
    match e {
        image::ImageError::Limits(_) => ImageError::OverMemory,
        image::ImageError::Unsupported(_) => ImageError::Unsupported,
        other => ImageError::Corrupt(one_line(&other.to_string())),
    }
}

/// First line of `s`, at most 80 characters.
fn one_line(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect()
}

/// `rgba` (`width × height`) scaled down to fit `max_side` (unchanged
/// when it already fits).
pub fn fit_down(rgba: image::RgbaImage, max_side: u32) -> image::RgbaImage {
    let (w, h) = rgba.dimensions();
    if w <= max_side && h <= max_side {
        return rgba;
    }
    let (nw, nh) = scaled(w, h, max_side);
    image::imageops::resize(&rgba, nw, nh, image::imageops::FilterType::Triangle)
}

/// `(w, h)` scaled to fit `side × side`, aspect kept, at least 1 × 1.
pub fn scaled(w: u32, h: u32, side: u32) -> (u32, u32) {
    let s = f64::from(side) / f64::from(w.max(h).max(1));
    let f = |v: u32| ((f64::from(v) * s).round() as u32).clamp(1, side.max(1));
    (f(w), f(h))
}

/// Decodes `bytes` (blocking; bounded by the caps).
pub fn decode(bytes: &[u8]) -> Result<PixelPage, ImageError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ImageError::TooLarge);
    }
    // Third-party decoders on hostile bytes: a panic costs this render
    // only (`crate::contain`), never the session.
    crate::contain::contained(|| decode_inner(bytes)).unwrap_or_else(|e| {
        Err(ImageError::Corrupt(one_line(&format!(
            "decoder failed: {e}"
        ))))
    })
}

/// The PNG bytes of the largest PNG-compressed entry of an ICO `bytes`
/// (QA-159), or `None` when the ICO has no PNG entry. Offsets and sizes are
/// bounds-checked; nothing is decoded here.
fn ico_png_entry(bytes: &[u8]) -> Option<Vec<u8>> {
    const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
    // ICONDIR: reserved(2) = 0, type(2) = 1, count(2).
    let count = usize::from(u16::from_le_bytes([*bytes.get(4)?, *bytes.get(5)?]));
    let mut best: Option<(u64, &[u8])> = None;
    for i in 0..count {
        let e = 6usize.checked_add(i.checked_mul(16)?)?;
        let entry = bytes.get(e..e.checked_add(16)?)?;
        // Width/height bytes are 0 for 256.
        let dim = |b: u8| if b == 0 { 256u64 } else { u64::from(b) };
        let area = dim(entry[0]) * dim(entry[1]);
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let off = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let data = bytes.get(off..off.checked_add(size)?)?;
        if data.starts_with(PNG_MAGIC) && best.is_none_or(|(a, _)| area > a) {
            best = Some((area, data));
        }
    }
    best.map(|(_, d)| d.to_vec())
}

/// Decodes `bytes` in `format` to a [`DynamicImage`](image::DynamicImage)
/// under the caps.
fn decode_reader(bytes: &[u8], format: ImageFormat) -> Result<image::DynamicImage, ImageError> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits());
    reader.decode().map_err(map_err)
}

fn decode_inner(bytes: &[u8]) -> Result<PixelPage, ImageError> {
    let (format, name) = format_of(bytes).ok_or(ImageError::Unsupported)?;
    let (w, h) = probe(bytes, format)?;
    let img = match decode_reader(bytes, format) {
        Ok(img) => img,
        // QA-159: the `image` crate's ICO decoder rejects an embedded PNG
        // that is not RGBA ("The PNG is not in RGBA format!"). Decode the
        // best PNG entry directly — PNG decoding handles RGB — under the
        // same caps; a non-PNG ICO keeps its original error.
        Err(e) if format == ImageFormat::Ico => match ico_png_entry(bytes) {
            Some(png) => decode_reader(&png, ImageFormat::Png)?,
            None => return Err(e),
        },
        Err(e) => return Err(e),
    };
    // Decoders must honour the header they were probed with; a mismatch
    // is re-checked rather than trusted.
    check_size(img.width(), img.height())?;
    let rgba = fit_down(img.into_rgba8(), MAX_OUTPUT_SIDE);
    let (width, height) = rgba.dimensions();
    Ok(PixelPage {
        id: next_pixel_id(),
        width,
        height,
        rgba: rgba.into_raw(),
        format: name,
        source: (w, h),
        text_not_drawn: false,
        page: None,
    })
}

/// Decodes raster images. See the [module docs](self).
#[derive(Debug, Clone, Copy, Default)]
pub struct ImageRenderer;

impl Renderer for ImageRenderer {
    fn id(&self) -> &'static str {
        IMAGE_ID
    }

    fn name(&self) -> &'static str {
        "Image"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::RasterImage]
    }

    fn needs_graphics(&self) -> bool {
        // Pixels, but half blocks draw them on any terminal.
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Available
    }

    fn render(
        &self,
        input: RenderInput,
        _limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        Box::pin(async move {
            let job = tokio::task::spawn_blocking(move || {
                if cancel.is_cancelled() {
                    return Err(RenderError::Cancelled);
                }
                decode(&input.body).map_err(|e| RenderError::Failed(e.to_string()))
            });
            match job.await {
                Ok(r) => r.map(RenderOutput::Pixels),
                Err(e) => Err(RenderError::Failed(format!("image decode failed: {e}"))),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A `w × h` PNG of one colour.
    pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    /// `png` with its IHDR claiming `w × h` (CRC fixed up).
    fn png_claiming(w: u32, h: u32) -> Vec<u8> {
        let mut p = png(1, 1);
        p[16..20].copy_from_slice(&w.to_be_bytes());
        p[20..24].copy_from_slice(&h.to_be_bytes());
        let crc = crc32(&p[12..29]);
        p[29..33].copy_from_slice(&crc.to_be_bytes());
        p
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    #[test]
    fn decodes_every_supported_format() {
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 100, 50, 255]));
        for (f, name) in FORMATS {
            let mut bytes = Vec::new();
            let r = if f == ImageFormat::Jpeg {
                image::DynamicImage::ImageRgba8(img.clone())
                    .to_rgb8()
                    .write_to(&mut Cursor::new(&mut bytes), f)
            } else {
                img.write_to(&mut Cursor::new(&mut bytes), f)
            };
            if r.is_err() {
                // No encoder for this format in the build (WebP lossy):
                // decoding is covered by the fixtures below.
                continue;
            }
            let p = decode(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                (p.width, p.height, p.source, p.format),
                (3, 2, (3, 2), name)
            );
            assert_eq!(p.rgba.len(), 3 * 2 * 4);
        }
    }

    #[test]
    fn gif_shows_its_first_frame() {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame};
        let mut bytes = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut bytes);
            for c in [[255, 0, 0, 255], [0, 0, 255, 255]] {
                let f = Frame::from_parts(
                    image::RgbaImage::from_pixel(2, 2, image::Rgba(c)),
                    0,
                    0,
                    Delay::from_numer_denom_ms(100, 1),
                );
                enc.encode_frame(f).unwrap();
            }
        }
        let p = decode(&bytes).unwrap();
        assert_eq!(&p.rgba[..4], &[255, 0, 0, 255]);
    }

    /// QA-159: an ICO whose single entry is a PNG in RGB (not RGBA) — what
    /// Pillow writes from an RGB source — renders by decoding the embedded
    /// PNG directly, rather than failing with "not in RGBA format".
    #[test]
    fn ico_with_an_embedded_rgb_png_renders() {
        let rgb = image::RgbImage::from_pixel(16, 16, image::Rgb([10, 200, 40]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let mut ico = vec![0u8, 0, 1, 0, 1, 0]; // reserved, type=1, count=1
        ico.extend_from_slice(&[16, 16, 0, 0]); // width, height, colours, reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bit count
        ico.extend_from_slice(&u32::try_from(png.len()).unwrap().to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes()); // image offset = 6 + 16
        ico.extend_from_slice(&png);
        assert_eq!(super::ico_png_entry(&ico).as_deref(), Some(&png[..]));
        let p = decode(&ico).unwrap();
        assert_eq!((p.width, p.height, p.format), (16, 16, "ICO"));
        assert_eq!(&p.rgba[..4], &[10, 200, 40, 255]);
    }

    #[test]
    fn pixel_bombs_and_huge_dimensions_are_refused_before_decoding() {
        // 16k × 16k is 256 Mpx: over the pixel cap though each side fits.
        let e = decode(&png_claiming(16_000, 16_000)).unwrap_err();
        assert_eq!(
            e,
            ImageError::TooManyPixels {
                width: 16_000,
                height: 16_000
            }
        );
        // A side over the cap.
        assert!(matches!(
            decode(&png_claiming(100_000, 1)),
            Err(ImageError::TooManyPixels { .. })
        ));
        // A zero side (the PNG decoder or the check refuses it).
        assert!(decode(&png_claiming(0, 5)).is_err());
        assert_eq!(check_size(0, 1), Err(ImageError::Empty));
        assert!(check_size(MAX_DIMENSION, 1024).is_ok());
        assert!(check_size(4096, 4097).is_err(), "just over 16 Mpx");
    }

    #[test]
    fn large_images_are_kept_scaled_down() {
        let p = decode(&png(4000, 1000)).unwrap();
        assert_eq!((p.width, p.height), (MAX_OUTPUT_SIDE, 512));
        assert_eq!(p.source, (4000, 1000));
        assert_eq!(scaled(1, 10_000, 2048), (1, 2048));
    }

    #[test]
    fn malformed_and_truncated_files_fail_cleanly() {
        let good = png(8, 8);
        for cut in [9, 20, 33, 40] {
            let r = decode(&good[..cut]);
            assert!(r.is_err(), "cut at {cut}: {r:?}");
        }
        // Cut in the data or the trailer: the decoder may salvage the
        // rows it has; it never panics.
        for cut in [good.len() / 2, good.len() - 13, good.len() - 1] {
            let _ = decode(&good[..cut]);
        }
        assert_eq!(decode(b"not an image"), Err(ImageError::Unsupported));
        assert_eq!(decode(b""), Err(ImageError::Unsupported));
        // Magic only.
        for magic in [
            &b"\x89PNG\r\n\x1a\n"[..],
            b"\xff\xd8\xff",
            b"GIF89a",
            b"RIFF\0\0\0\0WEBP",
            b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x28\0\0\0",
            b"\0\0\x01\0\x01\0",
        ] {
            assert!(decode(magic).is_err(), "{magic:?}");
        }
        // A BMP header claiming a huge image.
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&[0; 12]);
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&1_000_000i32.to_le_bytes());
        bmp.extend_from_slice(&1_000_000i32.to_le_bytes());
        bmp.extend_from_slice(&[1, 0, 32, 0]);
        bmp.extend_from_slice(&[0; 24]);
        assert!(decode(&bmp).is_err());
    }

    #[test]
    fn over_the_input_cap_is_refused() {
        let mut big = png(1, 1);
        big.resize(MAX_INPUT_BYTES + 1, 0);
        assert_eq!(decode(&big), Err(ImageError::TooLarge));
    }

    /// A tiny GIF: `screen` logical size, one 1×1 frame, `frames` times.
    fn gif(screen: (u16, u16), frames: usize) -> Vec<u8> {
        let mut g = b"GIF89a".to_vec();
        g.extend_from_slice(&screen.0.to_le_bytes());
        g.extend_from_slice(&screen.1.to_le_bytes());
        // Global colour table of 2 entries.
        g.extend_from_slice(&[0x80, 0, 0, 255, 0, 0, 0, 0, 255]);
        for _ in 0..frames {
            g.extend_from_slice(&[0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
            // LZW min code size 2, one sub-block: clear, 0, end.
            g.extend_from_slice(&[2, 2, 0x44, 0x01, 0]);
        }
        g.push(0x3b);
        g
    }

    /// QA R3: a GIF claiming a 65535² logical screen is refused from its
    /// header (nothing allocated); thousands of frames cost the first
    /// only.
    #[test]
    fn gif_screen_and_frame_bombs_are_bounded() {
        assert!(matches!(
            decode(&gif((65_535, 65_535), 1)),
            Err(ImageError::TooManyPixels { .. })
        ));
        let t = crate::test_clock::Work::start();
        let p = decode(&gif((1, 1), 100_000)).unwrap();
        assert_eq!((p.width, p.height), (1, 1));
        assert!(t.cpu() < std::time::Duration::from_secs(5));
    }

    /// QA R3: an ICO whose embedded PNG claims a huge size (the directory
    /// says 256 × 256) is refused, without a panic or a big allocation.
    #[test]
    fn ico_with_a_lying_png_is_refused() {
        let inner = png_claiming(60_000, 60_000);
        let mut ico = vec![0, 0, 1, 0, 1, 0];
        ico.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&u32::try_from(inner.len()).unwrap().to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(&inner);
        assert!(decode(&ico).is_err());
    }

    /// QA R3: a zlib bomb inside a PNG is bounded by its (capped) header
    /// size: a 4096 × 4096 RGBA image of zeros (64 MiB decoded from about
    /// 64 KiB) decodes within the caps and is kept scaled down.
    #[test]
    fn png_zlib_bombs_are_bounded_by_the_header() {
        let img = image::RgbaImage::new(4096, 4096);
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        assert!(bytes.len() < 1024 * 1024, "{}", bytes.len());
        let p = decode(&bytes).unwrap();
        assert_eq!((p.width, p.height), (MAX_OUTPUT_SIDE, MAX_OUTPUT_SIDE));
        // One pixel more than the cap is refused before inflating.
        assert!(matches!(
            decode(&png_claiming(4096, 4097)),
            Err(ImageError::TooManyPixels { .. })
        ));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Arbitrary bytes behind each format's magic never panic.
        #[test]
        fn decoding_never_panics(
            magic in 0usize..6,
            tail in proptest::collection::vec(any::<u8>(), 0..512),
        ) {
            let mut bytes: Vec<u8> = match magic {
                0 => b"\x89PNG\r\n\x1a\n".to_vec(),
                1 => b"\xff\xd8\xff".to_vec(),
                2 => b"GIF89a".to_vec(),
                3 => b"RIFF\0\0\0\0WEBPVP8 ".to_vec(),
                4 => b"BM".to_vec(),
                _ => b"\0\0\x01\0".to_vec(),
            };
            bytes.extend_from_slice(&tail);
            let _ = decode(&bytes);
        }

        /// A valid PNG with bytes flipped or cut never panics.
        #[test]
        fn mutated_pngs_never_panic(
            flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..8),
            cut in any::<usize>(),
        ) {
            let mut bytes = png(5, 4);
            let n = bytes.len();
            for (at, b) in flips {
                bytes[at % n] ^= b;
            }
            bytes.truncate(cut % (n + 1));
            let _ = decode(&bytes);
        }
    }
}
