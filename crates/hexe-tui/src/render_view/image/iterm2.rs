//! iTerm2 inline images (builtin backend): `ESC ] 1337 ; File=inline=1;…:
//! <base64 PNG> BEL`, sized in cells (`width=`/`height=` are cell counts;
//! the picture was already scaled to their pixels, so the aspect holds),
//! cursor not moved where supported (`doNotMoveCursor=1`; the terminal
//! layer saves and restores it anyway). Wrapped for tmux passthrough
//! inside tmux.

use base64::Engine as _;

use super::kitty::wrap;

/// The escape that shows `rgb` (`w × h`, 3 bytes a pixel) over `cols ×
/// rows` cells at the cursor; `None` if PNG encoding failed.
pub fn encode(rgb: &[u8], w: u32, h: u32, cols: u16, rows: u16, tmux: bool) -> Option<Vec<u8>> {
    let png = png(rgb, w, h)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let mut seq = format!(
        "\x1b]1337;File=inline=1;size={};width={cols};height={rows};preserveAspectRatio=0;doNotMoveCursor=1:",
        png.len()
    )
    .into_bytes();
    seq.extend_from_slice(b64.as_bytes());
    seq.push(0x07);
    Some(wrap(&seq, tmux))
}

/// `rgb` as a PNG file.
pub fn png(rgb: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    use image::ImageEncoder as _;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(rgb, w, h, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}
