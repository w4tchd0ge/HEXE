//! The kitty graphics protocol (builtin backend): transmit-and-display
//! (`a=T`) of 24-bit RGB, zlib-compressed when that pays, base64 in chunks
//! of [`CHUNK`], scaled by the terminal to `c × r` cells, cursor not moved
//! (`C=1`), replies suppressed (`q=2`, so nothing lands on stdin). Each
//! picture gets its own image id, deleted with its data (`a=d,d=I`) when it
//! leaves the screen. Inside tmux each escape is wrapped for passthrough
//! (it only shows when the user enabled `allow-passthrough`; hexe never
//! changes that setting).
//!
//! Inside tmux (and with `[render] kitty_placeholders`) the picture is not
//! placed at the cursor, which there is the outer terminal's, not the
//! pane's (renderer audit D4). [`encode_virtual`] transmits it with a
//! **virtual placement** (`U=1`) and the cells show it through Unicode
//! placeholders ([`super::placeholder`]).

use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

use base64::Engine as _;

/// Base64 bytes per chunk (the protocol's maximum is 4096).
pub const CHUNK: usize = 4096;

/// Raw payloads at most this long are sent uncompressed.
pub const COMPRESS_OVER: usize = 1024;

/// First image id handed out ("hx" in the high bytes, so ours are
/// recognisable in a kitty debug log).
const FIRST_ID: u32 = 0x6878_0001;

static NEXT: AtomicU32 = AtomicU32::new(FIRST_ID);

/// A fresh image id (never 0).
pub fn next_id() -> u32 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    if id == 0 {
        NEXT.fetch_add(1, Ordering::Relaxed)
    } else {
        id
    }
}

/// Wraps `seq` for tmux passthrough (`ESC P tmux; … ESC \`, inner ESCs
/// doubled) when `tmux`.
pub fn wrap(seq: &[u8], tmux: bool) -> Vec<u8> {
    if !tmux {
        return seq.to_vec();
    }
    let mut out = Vec::with_capacity(seq.len() + 16);
    out.extend_from_slice(b"\x1bPtmux;");
    for &b in seq {
        if b == 0x1b {
            out.push(0x1b);
        }
        out.push(b);
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

/// The escapes that show `rgb` (`w × h` pixels, 3 bytes each) as image
/// `id` over `cols × rows` cells at the cursor.
pub fn encode(rgb: &[u8], w: u32, h: u32, cols: u16, rows: u16, id: u32, tmux: bool) -> Vec<u8> {
    transmit(rgb, (w, h), (cols, rows), id, tmux, false)
}

/// The escapes that transmit `rgb` as image `id` with a virtual placement
/// of `cols × rows` cells (`U=1`): nothing is drawn until placeholder
/// cells carrying `id` are on screen ([`super::placeholder`]).
pub fn encode_virtual(
    rgb: &[u8],
    w: u32,
    h: u32,
    cols: u16,
    rows: u16,
    id: u32,
    tmux: bool,
) -> Vec<u8> {
    transmit(rgb, (w, h), (cols, rows), id, tmux, true)
}

/// [`encode`] or, with `placeholders`, [`encode_virtual`].
fn transmit(
    rgb: &[u8],
    (w, h): (u32, u32),
    (cols, rows): (u16, u16),
    id: u32,
    tmux: bool,
    placeholders: bool,
) -> Vec<u8> {
    let (payload, compressed) = if rgb.len() > COMPRESS_OVER {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        match z.write_all(rgb).and_then(|()| z.finish()) {
            Ok(v) => (v, true),
            Err(_) => (rgb.to_vec(), false),
        }
    } else {
        (rgb.to_vec(), false)
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(payload);
    let chunks: Vec<&[u8]> = if b64.is_empty() {
        vec![&[][..]]
    } else {
        b64.as_bytes().chunks(CHUNK).collect()
    };
    let mut out = Vec::with_capacity(b64.len() + chunks.len() * 32 + 64);
    let last = chunks.len().saturating_sub(1);
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i < last);
        let mut seq = Vec::with_capacity(chunk.len() + 64);
        if i == 0 {
            let z = if compressed { ",o=z" } else { "" };
            let u = if placeholders { ",U=1" } else { "" };
            let _ = write!(
                seq,
                "\x1b_Ga=T{u},f=24,s={w},v={h},i={id},c={cols},r={rows},C=1,q=2{z},m={more};"
            );
        } else {
            let _ = write!(seq, "\x1b_Gm={more},q=2;");
        }
        seq.extend_from_slice(chunk);
        seq.extend_from_slice(b"\x1b\\");
        out.extend_from_slice(&wrap(&seq, tmux));
    }
    out
}

/// `seq` (from [`encode`]) with its size in cells changed from `old` to
/// `new` (`cols, rows`): the terminal scales the same pixels to the new
/// cells (audit D7, the picture shown while a new size is encoded).
/// `None` when the header is not where [`encode`] puts it.
pub fn resized(seq: &[u8], old: (u16, u16), new: (u16, u16)) -> Option<Vec<u8>> {
    let from = format!(",c={},r={},C=1", old.0, old.1);
    let to = format!(",c={},r={},C=1", new.0, new.1);
    replace_in_head(seq, from.as_bytes(), to.as_bytes())
}

/// `seq` with the first `from` in its first [`HEAD`] bytes replaced by
/// `to`.
pub(super) fn replace_in_head(seq: &[u8], from: &[u8], to: &[u8]) -> Option<Vec<u8>> {
    /// Both encoders' headers end well before this.
    const HEAD: usize = 256;
    let head = seq.get(..seq.len().min(HEAD))?;
    let at = head.windows(from.len().max(1)).position(|w| w == from)?;
    let mut out = Vec::with_capacity(seq.len() + to.len());
    out.extend_from_slice(seq.get(..at)?);
    out.extend_from_slice(to);
    out.extend_from_slice(seq.get(at + from.len()..)?);
    Some(out)
}

/// Deletes image `id`, its placements (virtual ones too) and its data.
pub fn delete(id: u32, tmux: bool) -> Vec<u8> {
    wrap(format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\").as_bytes(), tmux)
}
