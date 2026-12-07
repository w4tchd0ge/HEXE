//! Half blocks: a picture as `▀` cells, the top pixel in the foreground and
//! the bottom one in the background. Works on every terminal; the colours
//! follow the theme's depth (truecolor, the xterm 256 cube, the 16 named
//! colours). Without colour (`NO_COLOR`, `[ui] color = "none"`) each cell is
//! a shade (` ░▒▓█`) by brightness, inverted on a light background.

use hexe_core::render::PixelPage;
use ratatui::style::Color;

use super::ImageKey;
use crate::theme::color::{nearest_256, xterm_rgb, Rgb};
use crate::theme::Depth;

/// The upper half block.
pub const UPPER: char = '▀';

/// Shades from empty to full, for no-colour pictures.
pub const SHADES: [char; 5] = [' ', '░', '▒', '▓', '█'];

/// One cell of a half-block picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HalfCell {
    /// The glyph.
    pub symbol: char,
    /// Foreground (the top pixel).
    pub fg: Color,
    /// Background (the bottom pixel).
    pub bg: Color,
}

/// `img` at `w × h` (triangle filter). The scaling runs inside the
/// `image` crate (`DynamicImage`, not a generic instantiated here), so it
/// is optimised in dev builds too: instantiated here it took a second
/// for every slice of a page wider than the pane (a fixed viewport), and
/// such a page seemed not to scroll (renderer audit run 3, S2). Measured
/// in a release build: 44 ms for a 2560 × 2845 px slice into 864 × 954.
fn resized(img: image::RgbaImage, w: u32, h: u32) -> image::RgbaImage {
    use image::imageops::FilterType::Triangle;
    if img.dimensions() == (w, h) {
        return img;
    }
    image::DynamicImage::ImageRgba8(img)
        .resize_exact(w, h, Triangle)
        .into_rgba8()
}

/// `page` resized to `w × h` and composited onto `bg`, as RGB rows.
pub fn scaled_rgb(page: &PixelPage, w: u32, h: u32, bg: [u8; 3]) -> Vec<u8> {
    let (w, h) = (w.max(1), h.max(1));
    let src = image::RgbaImage::from_raw(page.width, page.height, page.rgba.clone());
    let resized = match src {
        Some(img) => resized(img, w, h),
        // A page whose buffer does not match its size: draw nothing (the
        // background) rather than guess.
        None => image::RgbaImage::new(w, h),
    };
    let mut out = Vec::with_capacity(resized.as_raw().len() / 4 * 3);
    for p in resized.pixels() {
        let [r, g, b, a] = p.0;
        let mix = |c: u8, under: u8| -> u8 {
            let a = u16::from(a);
            ((u16::from(c) * a + u16::from(under) * (255 - a) + 127) / 255) as u8
        };
        out.extend_from_slice(&[mix(r, bg[0]), mix(g, bg[1]), mix(b, bg[2])]);
    }
    out
}

/// `c` at `depth` (`None` for no colour).
pub fn color_at(c: Rgb, depth: Depth) -> Color {
    match depth {
        Depth::TrueColor => c.color(),
        Depth::C256 => Color::Indexed(nearest_256(c)),
        Depth::C16 => Color::Indexed(nearest_16(c)),
        Depth::None => Color::Reset,
    }
}

/// The nearest of the 16 named colours (xterm's defaults), as its index.
pub fn nearest_16(c: Rgb) -> u8 {
    let dist = |o: Rgb| {
        let d = |a: u8, b: u8| {
            let v = i32::from(a) - i32::from(b);
            v * v
        };
        2 * d(c.0, o.0) + 4 * d(c.1, o.1) + 3 * d(c.2, o.2)
    };
    (0..16u8).min_by_key(|&i| dist(xterm_rgb(i))).unwrap_or(0)
}

/// The half-block cells of `page` for `key` (`cols × rows`, row-major).
pub fn encode(page: &PixelPage, key: &ImageKey) -> Vec<HalfCell> {
    let cols = u32::from(key.cols.max(1));
    let rows = u32::from(key.rows.max(1));
    let rgb = scaled_rgb(page, cols, rows * 2, key.mode.bg);
    cells(&rgb, cols, rows, key.mode.depth, key.mode.light)
}

/// Cells from `rgb` (`cols × 2·rows` pixels).
pub fn cells(rgb: &[u8], cols: u32, rows: u32, depth: Depth, light: bool) -> Vec<HalfCell> {
    let px = |x: u32, y: u32| -> Rgb {
        let i = ((y * cols + x) * 3) as usize;
        match rgb.get(i..i + 3) {
            Some(&[r, g, b]) => Rgb(r, g, b),
            _ => Rgb(0, 0, 0),
        }
    };
    let mut out = Vec::with_capacity((cols * rows) as usize);
    for y in 0..rows {
        for x in 0..cols {
            let (top, bottom) = (px(x, 2 * y), px(x, 2 * y + 1));
            out.push(if depth == Depth::None {
                let l = (top.luminance() + bottom.luminance()) / 2.0;
                let l = if light { 1.0 - l } else { l };
                let i = ((l * SHADES.len() as f64) as usize).min(SHADES.len() - 1);
                HalfCell {
                    symbol: SHADES[i],
                    fg: Color::Reset,
                    bg: Color::Reset,
                }
            } else {
                HalfCell {
                    symbol: UPPER,
                    fg: color_at(top, depth),
                    bg: color_at(bottom, depth),
                }
            });
        }
    }
    out
}
