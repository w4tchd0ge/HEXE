//! iTerm2 inline images (builtin backend): `ESC ] 1337 ; File=inline=1;…:
//! <base64 PNG> BEL`, sized in cells (`width=`/`height=` are cell counts).
//! The picture was already scaled to their pixels; `preserveAspectRatio=1`
//! keeps its aspect even when the terminal's real cell is not the one it
//! was scaled for (renderer audit D2: it is then letterboxed inside its
//! cells, never squeezed). Cursor not moved where supported (`doNotMoveCursor=1`; the terminal
//! layer saves and restores it anyway). Wrapped for tmux passthrough
//! inside tmux.
//!
//! The box is never changed afterwards (renderer audit R11): an encoding
//! is only ever shown over the cells it was made for, never rescaled by
//! the terminal into another box. The protocol has no way to show a part
//! of a picture, so the part of an older picture that is left in a
//! smaller rect is cut from the pixels kept beside the escape
//! ([`super::Pixels`]) and framed as a picture of its own (run 3, S4).

use base64::Engine as _;

use super::kitty::wrap;

/// The escape that shows `rgb` (`w × h`, 3 bytes a pixel) over `cols ×
/// rows` cells at the cursor; `None` if PNG encoding failed.
pub fn encode(rgb: &[u8], w: u32, h: u32, cols: u16, rows: u16, tmux: bool) -> Option<Vec<u8>> {
    let png = png(rgb, w, h)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let mut seq = format!(
        "\x1b]1337;File=inline=1;size={};width={cols};height={rows};preserveAspectRatio=1;doNotMoveCursor=1:",
        png.len()
    )
    .into_bytes();
    seq.extend_from_slice(b64.as_bytes());
    seq.push(0x07);
    Some(wrap(&seq, tmux))
}

/// `seq` (from [`encode`]) filling its `width × height` cells exactly
/// (`preserveAspectRatio=0`; renderer audit run 4, R4-6): with the aspect
/// kept, WezTerm sizes the picture by its width, so a picture scaled for
/// a narrower cell than the terminal's ran a row or two past its cells
/// (over the footer) after a font zoom, until the new cell was measured.
/// `None` when the header is not where [`encode`] puts it.
pub fn exact_box(seq: &[u8]) -> Option<Vec<u8>> {
    super::kitty::replace_in_head(seq, b";preserveAspectRatio=1;", b";preserveAspectRatio=0;")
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
