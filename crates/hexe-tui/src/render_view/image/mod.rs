//! Pictures in the Render view (R3): fitting, the two image backends,
//! the encoded-image store and what a frame asks the terminal layer to
//! draw.
//!
//! # Backends
//!
//! - **builtin** (default): our own encoders ([`halfblocks`], [`kitty`],
//!   [`iterm2`], [`sixel`]), safe Rust, MSRV 1.88, no side effects on the
//!   user's terminal or tmux.
//! - **`ratatui-image`** (cargo feature `render-ratatui-image`, Rust ≥
//!   1.90): its protocols drawn as ratatui widgets. Its `Picker` is built
//!   from the probe's cell size and protocol, never by querying stdin
//!   (A6 single reader). Under tmux it is used only with `[render]
//!   allow_tmux_passthrough = true`, because building a picker there runs
//!   `tmux set -p allow-passthrough on` ([`select`]).
//!
//! # Rule 4: drawing stays pure
//!
//! Escape sequences never go through the draw pass. Drawing a picture
//! writes **half blocks** into the frame (the picture itself on a terminal
//! without graphics, the fallback under the pixels otherwise) and records
//! an [`ImagePlacement`] in the hit map. After ratatui flushed the frame,
//! the terminal layer ([`layer::ImageLayer`]) writes the protocol bytes
//! for placements that are new or moved, and deletes (kitty) the ones that
//! went away; sixel and iTerm2 pictures disappear when ratatui redraws the
//! cells they covered, which it does because those cells change (and are
//! written again when the cells under a picture that stays change,
//! [`ImagePlacement::under`]).
//!
//! # kitty inside tmux (renderer audit D4)
//!
//! There a picture placed at the cursor lands at the outer terminal's
//! cursor, so builtin kitty draws through Unicode placeholders
//! ([`placeholder`], [`ImageMode::placeholders`]): the frame holds the
//! picture's cells as text over the half blocks' background
//! ([`draw_placeholders`]) and the layer only transmits the image, before
//! the frame is flushed ([`layer::ImageLayer::sync_virtual`]).
//!
//! # Overlays (renderer audit D5)
//!
//! Only a placement that an overlay's box, a menu or a toast actually
//! covers gets no pixels until it is uncovered ([`settle`]): a picture
//! beside the palette stays a picture. Where the half blocks themselves
//! show under a dimming backdrop (no pixel protocol, or a covered
//! picture), both halves of every `▀` are dimmed by the same amount
//! ([`save_half_blocks`], [`dim_half_blocks`]); dimming only the
//! foreground, as the backdrop does for text, left every other pixel row
//! bright (stripes).
//!
//! # No blink while a new size is encoded (renderer audit D7, R6, R11)
//!
//! A resize, a scroll step or a re-render needs a new encoding. Until it
//! lands the pane keeps showing the encoding it drew last
//! ([`LastPicture`]) **at its own size**, from its top-left corner,
//! clipped to the new rect ([`stale_for`]): never scaled, so its text
//! keeps its shape. Its pixels are written again when the terminal can
//! show that part of them without scaling the source again: the whole
//! picture when it still fits (a Sixel made for another cell at its own
//! pixel size, over the new cells those pixels take; run 5, R5-5), a part
//! of it on kitty, which crops ([`Encoded::escape_for`]; through
//! placeholders the picture stays as it is and the frame holds only the
//! cells of the part left, [`layer`]), and on Sixel and iTerm2 that part
//! cut out of the old encoding's own pixels ([`sixel::cropped`],
//! [`Pixels`]; run 3, S4: no frame of blurred half blocks in between).
//! A part too large to cut in the draw step (a 4K page) is cut on the
//! blocking pool first of all ([`cut`], [`PartKey`]; run 4, R4-1); until
//! it lands its cells are blank ([`blank_under`]), so whatever of the old
//! pixels the terminal still shows there stays, and nothing blurred
//! shows. Only where none of that is possible (an iTerm2 picture too
//! large to keep its pixels) the
//! same part of its half blocks is drawn. The `Scaling the picture…` spinner only shows
//! when the pane never drew this response.
//!
//! A page whose render follows the pane's width and is being rendered
//! again for a narrower pane is treated the same way ([`page_clip_at`]): its
//! left part is shown pixel for pixel until the new render lands, not the
//! whole page scaled down for the fraction of a second in between.
//!
//! A pane that grew keeps the old, narrower page as it is, and the cells
//! beside it take the colour of the page's edge until the render for the
//! new width lands ([`fill_beside`]; run 3, S6: no blank strip).
//!
//! Scaling and encoding run on tokio's blocking pool ([`encode`], via
//! `EngineHandle::encode_image`); a frame draws only what the
//! [`ImageStore`] already holds and records what it still needs.

pub mod halfblocks;
pub mod iterm2;
pub mod kitty;
pub mod layer;
pub mod placeholder;
#[cfg(feature = "render-ratatui-image")]
pub mod rimage;
pub mod sixel;

use std::collections::HashMap;
use std::sync::Arc;

use hexe_core::render::{GraphicsProtocol, PixelPage, RenderOutput, Rendered};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

use crate::theme::Depth;

pub use halfblocks::HalfCell;

/// True when this build has the `ratatui-image` backend.
pub const RATATUI_IMAGE_COMPILED: bool = cfg!(feature = "render-ratatui-image");

/// Notice when `ratatui-image` is chosen but not compiled in.
pub const NOT_COMPILED: &str = "ratatui-image isn't in this build · using builtin";

/// Notice when `ratatui-image` is chosen inside tmux without passthrough.
pub const NEEDS_PASSTHROUGH: &str =
    "ratatui-image needs allow_tmux_passthrough = true under tmux · using builtin";

/// Longest side of an encoded picture, pixels (whatever the cell size
/// the terminal claimed).
pub const MAX_ENCODE_SIDE: u32 = 4096;

/// Largest cell side believed, pixels (a hostile or broken probe reply
/// cannot make an encode huge).
pub const MAX_CELL_PX: u16 = 64;

/// Bytes of encoded pictures the store keeps.
pub const STORE_BUDGET: usize = 64 * 1024 * 1024;

/// Most pixels of an iTerm2 picture kept beside its escape ([`Pixels`]):
/// three bytes each, charged to [`STORE_BUDGET`]. Enough for a 4K pane
/// (run 4, R4-1: a 4.6 Mpx page lost its pixels and blinked on shrink).
pub const KEEP_PIXELS: u64 = 8 * 1024 * 1024;

/// Most pixels of the part of an iTerm2 picture that is framed again in
/// the draw step ([`Encoded::escape_for`]). Measured in a release build:
/// 2.7 ms for 640 × 700 px (cut, PNG, base64), about 6 ms a megapixel.
pub const CUT_PIXELS: u64 = 1024 * 1024;

/// The pixels an escape was made from (`w × h`, RGB, 3 bytes each), kept
/// where the protocol cannot show a part of a picture (iTerm2), so the
/// part can be cut out later without scaling the source again
/// ([`Encoded::escape_for`]).
#[derive(Clone, PartialEq, Eq)]
pub struct Pixels {
    /// Width, pixels.
    pub w: u32,
    /// Height, pixels.
    pub h: u32,
    /// `w × h × 3` bytes, row-major.
    pub rgb: Vec<u8>,
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pixels({} × {})", self.w, self.h)
    }
}

impl Pixels {
    /// The top-left `w × h` pixels (`None` when they are not inside).
    pub fn top_left(&self, w: u32, h: u32) -> Option<Vec<u8>> {
        if w == 0 || h == 0 || w > self.w || h > self.h {
            return None;
        }
        let (row, keep) = (self.w as usize * 3, w as usize * 3);
        let mut out = Vec::with_capacity(keep * h as usize);
        for r in self.rgb.chunks_exact(row).take(h as usize) {
            out.extend_from_slice(r.get(..keep)?);
        }
        (out.len() == keep * h as usize).then_some(out)
    }
}

/// `[render] image_backend`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ImageBackend {
    /// Our own encoders.
    #[default]
    Builtin,
    /// `ratatui-image` (feature `render-ratatui-image`).
    RatatuiImage,
}

impl ImageBackend {
    /// Both, in cycle order.
    pub const ALL: [ImageBackend; 2] = [ImageBackend::Builtin, ImageBackend::RatatuiImage];

    /// The config value.
    pub fn key(self) -> &'static str {
        match self {
            ImageBackend::Builtin => "builtin",
            ImageBackend::RatatuiImage => "ratatui-image",
        }
    }

    /// The backend with config value `s`.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.key() == s)
    }
}

/// The backend that draws, from the setting, whether `ratatui-image` is
/// compiled in, tmux and `allow_tmux_passthrough`; with the muted notice
/// to show when it is not the one asked for.
pub fn select(
    choice: ImageBackend,
    compiled: bool,
    tmux: bool,
    allow_passthrough: bool,
) -> (ImageBackend, Option<&'static str>) {
    match choice {
        ImageBackend::Builtin => (ImageBackend::Builtin, None),
        ImageBackend::RatatuiImage if !compiled => (ImageBackend::Builtin, Some(NOT_COMPILED)),
        ImageBackend::RatatuiImage if tmux && !allow_passthrough => {
            (ImageBackend::Builtin, Some(NEEDS_PASSTHROUGH))
        }
        ImageBackend::RatatuiImage => (ImageBackend::RatatuiImage, None),
    }
}

/// Everything besides the picture and its size that changes an encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageMode {
    /// The backend drawing.
    pub backend: ImageBackend,
    /// The protocol.
    pub protocol: GraphicsProtocol,
    /// Colour depth (half blocks).
    pub depth: Depth,
    /// One cell in pixels (clamped to [`MAX_CELL_PX`]).
    pub cell: (u16, u16),
    /// Background transparency is composited onto.
    pub bg: [u8; 3],
    /// A light background (no-colour shading inverts).
    pub light: bool,
    /// Inside tmux (builtin kitty / iTerm2 use passthrough wrapping).
    pub tmux: bool,
    /// kitty pictures are shown through Unicode placeholders
    /// ([`placeholder`]; inside tmux, or `[render] kitty_placeholders`).
    pub placeholders: bool,
}

impl Default for ImageMode {
    fn default() -> Self {
        Self {
            backend: ImageBackend::Builtin,
            protocol: GraphicsProtocol::Halfblocks,
            depth: Depth::TrueColor,
            cell: crate::render_view::graphics::DEFAULT_CELL,
            bg: [0, 0, 0],
            light: false,
            tmux: false,
            placeholders: false,
        }
    }
}

impl ImageMode {
    /// `(backend · protocol)` for the footer: `builtin · kitty`.
    pub fn label(&self) -> String {
        format!("{} · {}", self.backend.key(), self.protocol.key())
    }

    /// True when pixels go out through the terminal layer (builtin with a
    /// pixel protocol).
    pub fn builtin_pixels(&self) -> bool {
        self.backend == ImageBackend::Builtin && self.protocol != GraphicsProtocol::Halfblocks
    }

    /// True when kitty pictures are virtual placements shown through
    /// placeholder cells (builtin kitty with [`Self::placeholders`]).
    pub fn kitty_placeholders(&self) -> bool {
        self.placeholders
            && self.backend == ImageBackend::Builtin
            && self.protocol == GraphicsProtocol::Kitty
    }

    /// The cell size, clamped to `1..=MAX_CELL_PX`.
    pub fn cell_px(&self) -> (u32, u32) {
        let c = |v: u16| u32::from(v.clamp(1, MAX_CELL_PX));
        (c(self.cell.0), c(self.cell.1))
    }
}

/// One encoding: a picture at a size in cells, in a mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageKey {
    /// [`PixelPage::id`].
    pub id: u64,
    /// Width in cells.
    pub cols: u16,
    /// Height in cells.
    pub rows: u16,
    /// The mode.
    pub mode: ImageMode,
    /// The slice of a page screenshot shown, `(top, height)` in source
    /// pixels (R5; `None`: the whole picture).
    pub crop: Option<(u32, u32)>,
    /// The source columns shown, `(left, width)` in source pixels
    /// ([`page_clip_at`], or a wide page panned, run 5 R5-1; `None`: all of
    /// them).
    pub clip: Option<(u32, u32)>,
}

/// A finished encoding.
pub struct Encoded {
    /// Half-block cells, row-major (`cols × rows`): drawn into the frame.
    pub cells: Vec<HalfCell>,
    /// Builtin pixel protocols: the bytes the terminal layer writes at the
    /// placement's top-left cell.
    pub escape: Option<Vec<u8>>,
    /// The kitty image id inside `escape` (deleted when it goes away).
    pub kitty_id: Option<u32>,
    /// iTerm2: the pixels inside `escape` (up to [`KEEP_PIXELS`]).
    pub pixels: Option<Pixels>,
    /// `ratatui-image`'s protocol, drawn as a widget.
    #[cfg(feature = "render-ratatui-image")]
    pub proto: Option<ratatui_image::protocol::Protocol>,
}

impl std::fmt::Debug for Encoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Encoded");
        d.field("cells", &self.cells.len())
            .field("escape", &self.escape.as_ref().map(Vec::len))
            .field("kitty_id", &self.kitty_id)
            .field("pixels", &self.pixels);
        #[cfg(feature = "render-ratatui-image")]
        d.field("proto", &self.proto.is_some());
        d.finish()
    }
}

impl Encoded {
    /// The escape that shows the top-left `cols × rows` cells of this
    /// encoding of `key`, at the scale it was made for (R6, R11: an older
    /// picture is cropped, never squeezed). The whole picture is the
    /// escape as it is. A part of it: kitty shows a source rectangle
    /// (`w=`, `h=`: the same pixels, only the header changes); a Sixel is
    /// cut to it ([`sixel::cropped`]: a pass over its bytes); an iTerm2
    /// picture is framed again from the pixels kept ([`Pixels`]). Both
    /// are made when the terminal layer is about to write them, once per
    /// rect, in the draw step: a few milliseconds, bounded by
    /// [`sixel::CROP_MAX_BYTES`] and [`CUT_PIXELS`] ([`Self::shows_part`]).
    /// `None` when there is no escape, or none for that part: a kitty
    /// picture shown through placeholders has none either, because the
    /// terminal fits the picture into the box of a virtual placement
    /// whatever source rectangle it names (run 3, S3; its cells crop it).
    pub fn escape_for(
        &self,
        key: &ImageKey,
        cols: u16,
        rows: u16,
    ) -> Option<std::borrow::Cow<'_, [u8]>> {
        use std::borrow::Cow;
        let escape = self.escape.as_deref()?;
        let old = (key.cols, key.rows);
        if old == (cols, rows) {
            return Some(Cow::Borrowed(escape));
        }
        if !self.shows_part(key, cols, rows) {
            return None;
        }
        let (w, h) = part_px(key, cols, rows);
        match key.mode.protocol {
            GraphicsProtocol::Kitty => {
                // `kitty::resized` sets the box in cells; the source
                // rectangle goes in front of it.
                let boxed = kitty::resized(escape, old, (cols, rows))?;
                let from = format!(",c={cols},r={rows},C=1");
                let to = format!(",w={w},h={h},c={cols},r={rows},C=1");
                kitty::replace_in_head(&boxed, from.as_bytes(), to.as_bytes()).map(Cow::Owned)
            }
            GraphicsProtocol::Sixel => {
                sixel::cropped(escape, w, sixel::rows_shown(h, key.mode.tmux)).map(Cow::Owned)
            }
            GraphicsProtocol::Iterm2 => {
                let cut = self.pixels.as_ref()?.top_left(w, h)?;
                iterm2::encode(&cut, w, h, cols, rows, key.mode.tmux).map(Cow::Owned)
            }
            GraphicsProtocol::Halfblocks => None,
        }
    }

    /// True when the top-left `cols × rows` cells of this encoding of
    /// `key`, less than the whole, can be shown without scaling its source
    /// again ([`Self::escape_for`]): always on kitty placed directly; a
    /// Sixel short enough to be cut in passing; an iTerm2 picture whose
    /// pixels were kept, when the part is small enough to be framed in
    /// passing. Not a kitty picture shown through placeholders: its cells
    /// crop it, its escape never changes.
    pub fn shows_part(&self, key: &ImageKey, cols: u16, rows: u16) -> bool {
        let Some(escape) = self.escape.as_deref() else {
            return false;
        };
        if cols == 0 || rows == 0 || cols > key.cols || rows > key.rows {
            return false;
        }
        match key.mode.protocol {
            GraphicsProtocol::Kitty => !key.mode.kitty_placeholders(),
            GraphicsProtocol::Sixel => escape.len() <= sixel::CROP_MAX_BYTES,
            GraphicsProtocol::Iterm2 => {
                let (w, h) = part_px(key, cols, rows);
                self.pixels.is_some() && u64::from(w) * u64::from(h) <= CUT_PIXELS
            }
            GraphicsProtocol::Halfblocks => false,
        }
    }

    /// True when the top-left `cols × rows` cells, less than the whole,
    /// can be cut off this encoding of `key` at any size by [`cut`] (off
    /// the UI thread): a builtin Sixel, or an iTerm2 picture whose pixels
    /// were kept.
    pub fn can_cut(&self, key: &ImageKey, cols: u16, rows: u16) -> bool {
        let part = cols > 0 && rows > 0 && cols <= key.cols && rows <= key.rows;
        let less = (cols, rows) != (key.cols, key.rows);
        let ours = key.mode.backend == ImageBackend::Builtin && self.escape.is_some();
        part && less
            && ours
            && match key.mode.protocol {
                GraphicsProtocol::Sixel => true,
                GraphicsProtocol::Iterm2 => self.pixels.is_some(),
                GraphicsProtocol::Kitty | GraphicsProtocol::Halfblocks => false,
            }
    }

    /// Approximate heap bytes.
    pub fn cost(&self) -> usize {
        self.cells.len() * std::mem::size_of::<HalfCell>()
            + self.escape.as_ref().map_or(0, Vec::len)
            + self.pixels.as_ref().map_or(0, |p| p.rgb.len())
            + 64
    }
}

/// The render a placement shows; equal when it is the same allocation
/// (so hit maps compare cheaply).
#[derive(Clone)]
pub struct ImageRef(pub Arc<Rendered>);

impl ImageRef {
    /// The pixels, if the render is a picture.
    pub fn page(&self) -> Option<&PixelPage> {
        match &self.0.output {
            RenderOutput::Pixels(p) => Some(p),
            RenderOutput::Text(_) => None,
        }
    }
}

impl PartialEq for ImageRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ImageRef {}

impl std::fmt::Debug for ImageRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ImageRef")
            .field(&self.page().map(|p| p.id))
            .finish()
    }
}

/// The encoding a pane drew last, kept so the next size has something to
/// show while it is encoded (audit D7; how: [`stale_for`]).
#[derive(Debug, Clone)]
pub struct LastPicture {
    /// What was drawn.
    pub key: ImageKey,
    /// Its encoding (kept alive here, whatever the store drops).
    pub enc: Arc<Encoded>,
    /// The render it came from.
    pub source: ImageRef,
    /// A page screenshot (drawn from the top-left; pictures are centred).
    pub page: bool,
}

/// An older encoding drawn in place of one that is not ready (audit D7).
#[derive(Debug, Clone)]
pub struct StalePicture {
    /// The encoding's own key (its size in cells is the one it was made
    /// for, not `rect`'s).
    pub key: ImageKey,
    /// Where it is drawn now, in cells: its top-left `rect.width ×
    /// rect.height` cells, one for one (never larger than `key`'s size).
    pub rect: Rect,
    /// The encoding.
    pub enc: Arc<Encoded>,
    /// That part of its pixels can be shown at `rect` without scaling the
    /// source again (same backend and protocol; the whole picture, or a
    /// part of it, [`Encoded::shows_part`]); false: half blocks only.
    pub pixels: bool,
    /// Its part for `rect` is too large to cut in the draw step and is cut
    /// on the blocking pool ([`PartKey`], run 4 R4-1): `pixels` once the
    /// store holds it ([`resolve_cut`]); until then its cells are blank
    /// and whatever the terminal still shows there stays.
    pub cut: bool,
    /// A Sixel made for another cell than the one now (renderer audit run
    /// 5, R5-5): the top-left `(w, h)` pixels of it are shown, at their
    /// own size, over the new cells `rect` covers. Its cells are blank,
    /// never its half blocks (laid out on the old cell's grid).
    pub px: Option<(u32, u32)>,
}

impl StalePicture {
    /// The escape that shows it at `rect` (not a part cut on the blocking
    /// pool, [`Self::cut`]): its own pixels, the whole or the part `rect`
    /// holds ([`Encoded::escape_for`], or [`Self::px`] of a Sixel made for
    /// another cell).
    pub fn escape(&self) -> Option<std::borrow::Cow<'_, [u8]>> {
        use std::borrow::Cow;
        let Some((w, h)) = self.px else {
            return self
                .enc
                .escape_for(&self.key, self.rect.width, self.rect.height);
        };
        let escape = self.enc.escape.as_deref()?;
        if (w, h) == sixel_px(&self.key) {
            return Some(Cow::Borrowed(escape));
        }
        sixel::cropped(escape, w, sixel::rows_shown(h, self.key.mode.tmux)).map(Cow::Owned)
    }

    /// The part of its encoding it shows.
    pub fn part_key(&self) -> PartKey {
        PartKey {
            key: self.key,
            cols: self.rect.width,
            rows: self.rect.height,
        }
    }
}

impl PartialEq for StalePicture {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.rect == other.rect
            && self.pixels == other.pixels
            && self.cut == other.cut
            && self.px == other.px
            && Arc::ptr_eq(&self.enc, &other.enc)
    }
}

impl Eq for StalePicture {}

/// How `last` is shown in `rect` under `mode` while the encoding wanted
/// there is not ready (R6, R11): at its own size in cells, its top-left
/// corner kept and whatever does not fit `rect` cut off; never scaled,
/// so its aspect is the one it was encoded with. The part shown sits at
/// `rect`'s top-left, or in its middle for a picture that is `centred`.
///
/// Pixels are shown when the source need not be scaled again: the whole
/// picture on every protocol (a Sixel is raw pixels: made for another
/// cell it keeps its pixel size, [`sixel_at_cell`]; kitty and iTerm2 are
/// sized in cells), and a part
/// of it wherever the encoding can be cut ([`Encoded::shows_part`]; run 3,
/// S4: Sixel and iTerm2 too, so a shrink shows no blurred frame).
/// Otherwise the same part of its half blocks is drawn. `None` when it
/// cannot stand in (another colour depth, nothing to draw).
pub fn stale_for(
    last: &LastPicture,
    mode: &ImageMode,
    rect: Rect,
    centred: bool,
) -> Option<StalePicture> {
    let key = last.key;
    if key.mode.depth != mode.depth || rect.is_empty() || last.enc.cells.is_empty() {
        return None;
    }
    let same_wire = mode.builtin_pixels()
        && key.mode.backend == mode.backend
        && key.mode.protocol == mode.protocol
        && key.mode.tmux == mode.tmux
        && key.mode.placeholders == mode.placeholders
        && last.enc.escape.is_some();
    if same_wire && mode.protocol == GraphicsProtocol::Sixel && key.mode.cell != mode.cell {
        return Some(sixel_at_cell(last, mode, rect, centred));
    }
    let (oc, or) = (key.cols.max(1), key.rows.max(1));
    let (cols, rows) = (oc.min(rect.width), or.min(rect.height));
    let whole = (cols, rows) == (oc, or);
    let part = whole || last.enc.shows_part(&key, cols, rows);
    // Raw Sixel pixels only fit the cell size they were made for.
    let same_cell = mode.protocol != GraphicsProtocol::Sixel || key.mode.cell == mode.cell;
    let pixels = same_wire
        && match mode.protocol {
            // Placed directly it has a source rectangle; through
            // placeholders its cells crop it.
            GraphicsProtocol::Kitty => true,
            GraphicsProtocol::Iterm2 | GraphicsProtocol::Sixel => part && same_cell,
            GraphicsProtocol::Halfblocks => false,
        };
    // Run 4, R4-1: a part too large to cut now is cut off the UI thread.
    let cut = same_wire && !part && same_cell && last.enc.can_cut(&key, cols, rows);
    let at = if centred {
        centre(rect, cols, rows)
    } else {
        Rect {
            width: cols,
            height: rows,
            ..rect
        }
    };
    Some(StalePicture {
        key,
        rect: at,
        enc: Arc::clone(&last.enc),
        pixels,
        cut,
        px: None,
    })
}

/// The pixel size of `key`'s Sixel: [`target_px`], inside tmux only its
/// whole bands ([`sixel::rows_shown`]).
fn sixel_px(key: &ImageKey) -> (u32, u32) {
    let (w, h) = target_px(key);
    (w, sixel::rows_shown(h, key.mode.tmux))
}

/// [`stale_for`] of a Sixel made for another cell than `mode`'s (renderer
/// audit run 5, R5-5: a font zoom or output scale showed blurred half
/// blocks until the new render landed). A Sixel is raw pixels, so its
/// old encoding is written again at its own size: over as many of the
/// new cells as its pixels take (rounded up, the last ones partly
/// covered), cut to `rect`'s pixels where it does not fit. A cut too
/// large for the draw step ([`sixel::CROP_MAX_BYTES`]) shows no pixels;
/// its cells stay blank either way ([`draw_stale`]).
fn sixel_at_cell(last: &LastPicture, mode: &ImageMode, rect: Rect, centred: bool) -> StalePicture {
    let key = last.key;
    let (ow, oh) = sixel_px(&key);
    let (cw, ch) = mode.cell_px();
    let cells = |px: u32, cell: u32, max: u16| {
        u16::try_from(px.div_ceil(cell))
            .unwrap_or(u16::MAX)
            .clamp(1, max.max(1))
    };
    let (cols, rows) = (cells(ow, cw, rect.width), cells(oh, ch, rect.height));
    let px = (ow.min(u32::from(cols) * cw), oh.min(u32::from(rows) * ch));
    let small = last
        .enc
        .escape
        .as_ref()
        .is_some_and(|e| e.len() <= sixel::CROP_MAX_BYTES);
    let at = if centred {
        centre(rect, cols, rows)
    } else {
        Rect {
            width: cols,
            height: rows,
            ..rect
        }
    };
    StalePicture {
        key,
        rect: at,
        enc: Arc::clone(&last.enc),
        pixels: px == (ow, oh) || small,
        cut: false,
        px: Some(px),
    }
}

/// A stand-in whose part is cut off the UI thread ([`StalePicture::cut`])
/// shows its pixels once `store` holds that part; a part that could not
/// be cut leaves it to its half blocks.
pub fn resolve_cut(s: &mut StalePicture, store: &ImageStore) {
    if !s.cut {
        return;
    }
    let part = s.part_key();
    if store.part_failed(&part) {
        s.cut = false;
    } else {
        s.pixels = store.part(&part).is_some();
    }
}

/// A picture a frame drew (or wants to): recorded in the hit map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePlacement {
    /// Where, in cells.
    pub rect: Rect,
    /// Which encoding.
    pub key: ImageKey,
    /// The render it comes from (for the encode job).
    pub source: ImageRef,
    /// The store held the encoding when the frame was drawn.
    pub ready: bool,
    /// Something was drawn over part of it after the pane.
    pub occluded: bool,
    /// Not ready: the older encoding drawn meanwhile (audit D7).
    pub stale: Option<StalePicture>,
    /// A fingerprint of the cells under a Sixel or iTerm2 picture as the
    /// frame left them ([`settle`]; 0 otherwise). When they change (a
    /// backdrop dims them), the terminal rewrites those cells and with
    /// them erases the pixels, so the layer writes the picture again.
    pub under: u64,
    /// The cells under its pixels were left blank, not given its half
    /// blocks ([`blank_under`]).
    pub blank: bool,
}

impl ImagePlacement {
    /// True when the frame showed the `Scaling the picture…` spinner for
    /// it: not ready and nothing older to show.
    pub fn spinning(&self) -> bool {
        !self.ready && self.stale.is_none()
    }

    /// True when an encode job is wanted: not ready, and not just an
    /// older picture shown under its own key (a pending re-render).
    pub fn wanted(&self) -> bool {
        !self.ready && self.stale.as_ref().is_none_or(|s| s.key != self.key)
    }

    /// The part its stand-in waits for (run 4, R4-1), if any.
    pub fn part_wanted(&self) -> Option<PartKey> {
        self.stale
            .as_ref()
            .filter(|s| !self.ready && s.cut && !s.pixels)
            .map(StalePicture::part_key)
    }
}

/// The top-left `cols × rows` cells of the encoding of `key`, cut off it
/// on the blocking pool ([`cut`]; renderer audit run 4, R4-1): what a
/// stand-in shows on Sixel and iTerm2 when its part is too large to be
/// cut in the draw step ([`Encoded::shows_part`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PartKey {
    /// The encoding cut.
    pub key: ImageKey,
    /// Width of the part, cells.
    pub cols: u16,
    /// Height of the part, cells.
    pub rows: u16,
}

/// Cut jobs ([`PartKey`]) running at a time, over all pictures.
pub const MAX_CUT_JOBS: usize = 2;

/// The escape that shows `part` of `enc` (the encoding of `part.key`),
/// made from the encoding itself, never from the source: a Sixel cut to
/// it ([`sixel::cropped`]: one pass over its bytes, whatever their
/// length), an iTerm2 picture framed again from the pixels kept
/// ([`Pixels`]). Blocking (tens of milliseconds for a 4K picture): the
/// cut job runs it on tokio's blocking pool. `None` when it cannot be cut
/// ([`Encoded::can_cut`]).
pub fn cut(enc: &Encoded, part: &PartKey) -> Option<Vec<u8>> {
    let (key, cols, rows) = (&part.key, part.cols, part.rows);
    if !enc.can_cut(key, cols, rows) {
        return None;
    }
    let escape = enc.escape.as_deref()?;
    let (w, h) = part_px(key, cols, rows);
    match key.mode.protocol {
        GraphicsProtocol::Sixel => sixel::cropped(escape, w, sixel::rows_shown(h, key.mode.tmux)),
        GraphicsProtocol::Iterm2 => {
            let px = enc.pixels.as_ref()?.top_left(w, h)?;
            iterm2::encode(&px, w, h, cols, rows, key.mode.tmux)
        }
        GraphicsProtocol::Kitty | GraphicsProtocol::Halfblocks => None,
    }
}

/// Encode jobs one picture may have running at a time: the one for the
/// size or slice shown when it started, and one for what is shown now.
pub const MAX_JOBS: usize = 2;

/// Encoded pictures, by key, bounded by [`STORE_BUDGET`]; plus which
/// pictures have encode jobs running: at most [`MAX_JOBS`] per picture, so
/// a resize drag or a held scroll key does not queue a job per step, and
/// the slice shown now never waits for the job of one scrolled past
/// (renderer audit run 3, S2).
#[derive(Debug, Default)]
pub struct ImageStore {
    entries: HashMap<ImageKey, (Arc<Encoded>, u64)>,
    pending: HashMap<u64, Vec<ImageKey>>,
    failed: std::collections::HashSet<ImageKey>,
    /// Parts cut off encodings (run 4, R4-1), in the same budget.
    parts: HashMap<PartKey, (Arc<Vec<u8>>, u64)>,
    parts_pending: std::collections::HashSet<PartKey>,
    parts_failed: std::collections::HashSet<PartKey>,
    tick: u64,
    bytes: usize,
}

/// What [`ImageStore::evict`] must keep.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Entry(ImageKey),
    Part(PartKey),
}

impl ImageStore {
    /// The encoding for `key`, if done.
    pub fn get(&self, key: &ImageKey) -> Option<&Arc<Encoded>> {
        self.entries.get(key).map(|(e, _)| e)
    }

    /// True if encoding `key` failed (not retried until the store is
    /// cleared).
    pub fn is_failed(&self, key: &ImageKey) -> bool {
        self.failed.contains(key)
    }

    /// True if picture `id` has a job running.
    #[cfg(test)]
    pub fn is_pending(&self, id: u64) -> bool {
        self.pending.get(&id).is_some_and(|jobs| !jobs.is_empty())
    }

    /// True if a job for `key` may start now: none runs for it, and its
    /// picture has fewer than [`MAX_JOBS`] running.
    pub fn can_start(&self, key: &ImageKey) -> bool {
        self.pending
            .get(&key.id)
            .is_none_or(|jobs| jobs.len() < MAX_JOBS && !jobs.contains(key))
    }

    /// Marks `key`'s job as running.
    pub fn start(&mut self, key: ImageKey) {
        let jobs = self.pending.entry(key.id).or_default();
        if !jobs.contains(&key) {
            jobs.push(key);
        }
    }

    /// Takes a finished job's result (`None`: it failed); false if the
    /// store no longer waited for it (cleared meanwhile).
    pub fn finish(&mut self, key: ImageKey, enc: Option<Arc<Encoded>>) -> bool {
        let Some(jobs) = self.pending.get_mut(&key.id) else {
            return false;
        };
        let Some(at) = jobs.iter().position(|k| *k == key) else {
            return false;
        };
        jobs.swap_remove(at);
        if jobs.is_empty() {
            self.pending.remove(&key.id);
        }
        let Some(enc) = enc else {
            self.failed.insert(key);
            return true;
        };
        self.tick += 1;
        self.bytes += enc.cost();
        if let Some((old, _)) = self.entries.insert(key, (enc, self.tick)) {
            self.bytes = self.bytes.saturating_sub(old.cost());
        }
        self.evict(Slot::Entry(key));
        true
    }

    /// Drops the least recently stored encodings and parts until the
    /// store is within [`STORE_BUDGET`], never `keep`.
    fn evict(&mut self, keep: Slot) {
        while self.bytes > STORE_BUDGET {
            let entry = self
                .entries
                .iter()
                .filter(|(k, _)| Slot::Entry(**k) != keep)
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, (_, t))| (*t, Slot::Entry(*k)));
            let part = self
                .parts
                .iter()
                .filter(|(k, _)| Slot::Part(**k) != keep)
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, (_, t))| (*t, Slot::Part(*k)));
            let oldest = match (entry, part) {
                (Some(e), Some(p)) => Some(if e.0 <= p.0 { e.1 } else { p.1 }),
                (e, p) => e.or(p).map(|(_, s)| s),
            };
            match oldest {
                Some(Slot::Entry(k)) => {
                    if let Some((e, _)) = self.entries.remove(&k) {
                        self.bytes = self.bytes.saturating_sub(e.cost());
                    }
                }
                Some(Slot::Part(k)) => {
                    if let Some((p, _)) = self.parts.remove(&k) {
                        self.bytes = self.bytes.saturating_sub(part_cost(&p));
                    }
                }
                None => break,
            }
        }
    }

    /// The part `part` of an encoding, if cut.
    pub fn part(&self, part: &PartKey) -> Option<&Arc<Vec<u8>>> {
        self.parts.get(part).map(|(p, _)| p)
    }

    /// True if cutting `part` failed (not retried until the store is
    /// cleared).
    pub fn part_failed(&self, part: &PartKey) -> bool {
        self.parts_failed.contains(part)
    }

    /// True if a cut job for `part` may start now: it is not held, not
    /// running, did not fail, and fewer than [`MAX_CUT_JOBS`] run.
    pub fn can_start_part(&self, part: &PartKey) -> bool {
        !self.parts.contains_key(part)
            && !self.parts_pending.contains(part)
            && !self.parts_failed.contains(part)
            && self.parts_pending.len() < MAX_CUT_JOBS
    }

    /// Marks `part`'s cut job as running.
    pub fn start_part(&mut self, part: PartKey) {
        self.parts_pending.insert(part);
    }

    /// Takes a finished cut job's result (`None`: it failed); false if
    /// the store no longer waited for it (cleared meanwhile).
    pub fn finish_part(&mut self, part: PartKey, bytes: Option<Arc<Vec<u8>>>) -> bool {
        if !self.parts_pending.remove(&part) {
            return false;
        }
        let Some(bytes) = bytes else {
            self.parts_failed.insert(part);
            return true;
        };
        self.tick += 1;
        self.bytes += part_cost(&bytes);
        if let Some((old, _)) = self.parts.insert(part, (bytes, self.tick)) {
            self.bytes = self.bytes.saturating_sub(part_cost(&old));
        }
        self.evict(Slot::Part(part));
        true
    }

    /// Forgets everything (settings, theme or protocol changed); running
    /// jobs' results are dropped when they land.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.pending.clear();
        self.failed.clear();
        self.parts.clear();
        self.parts_pending.clear();
        self.parts_failed.clear();
        self.bytes = 0;
    }

    /// Encodings held.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Heap bytes of a cut part.
fn part_cost(p: &[u8]) -> usize {
    p.len() + 64
}

/// What the draw pass needs to draw pictures.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImageCx<'a> {
    /// The encoded pictures (`None`: none can be drawn, e.g. tests).
    pub store: Option<&'a ImageStore>,
    /// How pictures are drawn now.
    pub mode: ImageMode,
    /// A muted note when the backend asked for is not the one drawing.
    pub notice: Option<&'static str>,
    /// Why the protocol drawing is not the one asked for or detected
    /// (`tmux passthrough off`): the footer says it after the protocol.
    pub why: Option<&'static str>,
    /// The `Scaling the picture…` spinner frame ([`ScalingClock`]).
    pub spin: usize,
    /// An overlay is open: `ratatui-image` pictures are drawn as half
    /// blocks (its Sixel / iTerm2 escapes would paint over the overlay;
    /// the builtin layer holds its pixels back by itself), and builtin
    /// Sixel / iTerm2 pictures keep their half blocks under the pixels for
    /// the backdrop to dim ([`blank_under`]).
    pub covered: bool,
}

impl ImageCx<'_> {
    /// The scaling spinner's glyph.
    pub fn spinner(&self) -> char {
        let s = &crate::render_view::SPINNER;
        s.get(self.spin % s.len()).copied().unwrap_or('·')
    }
}

/// The `Scaling the picture…` spinner (UX R3 request 3): runs while a
/// frame showed a placement that was not ready, at the Pending spinner's
/// [`crate::render_view::SPIN`] tick, and stops when none is waiting.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScalingClock {
    since: Option<std::time::Instant>,
    frame: usize,
}

impl ScalingClock {
    /// After a frame: `waiting` if it showed a placement not ready yet.
    pub fn drawn(&mut self, waiting: bool, now: std::time::Instant) {
        match (waiting, self.since) {
            (true, None) => {
                *self = Self {
                    since: Some(now),
                    frame: 0,
                }
            }
            (false, _) => *self = Self::default(),
            (true, Some(_)) => {}
        }
    }

    /// When the spinner next moves (`None`: nothing is waiting).
    pub fn deadline(&self) -> Option<std::time::Instant> {
        let n = u32::try_from(self.frame)
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        self.since
            .map(|s| s + crate::render_view::SPIN.saturating_mul(n))
    }

    /// Moves the spinner if due; true if it moved.
    pub fn tick(&mut self, now: std::time::Instant) -> bool {
        match (self.deadline(), self.since) {
            (Some(due), Some(since)) if now >= due => {
                let ms = now.saturating_duration_since(since).as_millis();
                let frames = ms / crate::render_view::SPIN.as_millis().max(1);
                self.frame = usize::try_from(frames).unwrap_or(0);
                true
            }
            _ => false,
        }
    }

    /// The frame to draw.
    pub fn frame(&self) -> usize {
        self.frame
    }
}

/// The size in cells a `w × h` picture is drawn at in `area` (`cols ×
/// rows` cells): its natural size (one image pixel per screen pixel; per
/// half block without a pixel protocol), scaled down to fit, aspect kept
/// by the cell size; never larger than the area, at least one cell.
pub fn fit(w: u32, h: u32, area: (u16, u16), mode: &ImageMode) -> (u16, u16) {
    let (cw, ch) = mode.cell_px();
    let (cw, ch) = (f64::from(cw), f64::from(ch));
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    // Natural size in screen pixels.
    let (nw, nh) = if mode.protocol == GraphicsProtocol::Halfblocks {
        (w * cw, h * ch / 2.0)
    } else {
        (w, h)
    };
    let (aw, ah) = (f64::from(area.0.max(1)), f64::from(area.1.max(1)));
    let s = (aw * cw / nw).min(ah * ch / nh).min(1.0);
    let cells = |v: f64, max: u16| -> u16 {
        let n = v.round();
        if n < 1.0 {
            1
        } else if n >= f64::from(max) {
            max.max(1)
        } else {
            n as u16
        }
    };
    (cells(nw * s / cw, area.0), cells(nh * s / ch, area.1))
}

/// The RGB of a theme colour, for compositing transparency (indexed
/// colours by xterm's table; the terminal default by the variant).
pub fn rgb_of(c: ratatui::style::Color, light: bool) -> [u8; 3] {
    use ratatui::style::Color;
    match c {
        Color::Rgb(r, g, b) => [r, g, b],
        Color::Indexed(i) => {
            let v = crate::theme::color::xterm_rgb(i);
            [v.0, v.1, v.2]
        }
        Color::Black => [0, 0, 0],
        Color::White => [255, 255, 255],
        _ if light => [255, 255, 255],
        _ => [0, 0, 0],
    }
}

/// `inner` (`cols × rows`) centred in `area`.
pub fn centre(area: Rect, cols: u16, rows: u16) -> Rect {
    let cols = cols.min(area.width);
    let rows = rows.min(area.height);
    Rect {
        x: area.x + (area.width - cols) / 2,
        y: area.y + (area.height - rows) / 2,
        width: cols,
        height: rows,
    }
}

/// Draws `enc`'s half blocks into `buf` at `rect`.
pub fn draw_cells(enc: &Encoded, rect: Rect, buf: &mut Buffer) {
    draw_clipped(enc, (rect.width, rect.height), rect, buf);
}

/// True when the cells under the pixels of a picture of `mode` are left
/// blank instead of holding its half blocks (renderer audit run 4,
/// R4-3): builtin Sixel and iTerm2, while no overlay is open (`covered`).
///
/// Those pixels go when the cells under them are written, and xterm
/// draws a frame's cells before it has decoded a large Sixel: half blocks
/// that changed with the picture (every scroll step, every new size)
/// showed for a frame before it. Blank cells are the same from one
/// picture to the next, so ratatui leaves them alone and the old picture
/// stays on screen until the new one is written over it (R4-1 too: a
/// stand-in waiting for its pixels shows the old ones, or nothing, never
/// blurred blocks). The terminal layer erases what a picture leaves
/// ([`layer::ImageLayer::take_repaint`]), since blank cells are often
/// what is drawn there next. Under an overlay the half blocks stay: they
/// are what the backdrop dims (audit D5). kitty pictures sit above the
/// cells and keep their half blocks.
pub fn blank_under(mode: &ImageMode, covered: bool) -> bool {
    !covered
        && mode.builtin_pixels()
        && matches!(
            mode.protocol,
            GraphicsProtocol::Sixel | GraphicsProtocol::Iterm2
        )
}

/// Blanks the cells of `rect` (their style stays: the pane's background).
pub fn draw_blank(rect: Rect, buf: &mut Buffer) {
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            if let Some(cell) = buf.cell_mut(Position::new(x, y)) {
                cell.set_char(' ');
            }
        }
    }
}

/// Draws the stand-in `s` into `buf`: blank cells when its pixels will be
/// written ([`blank_under`]), else its half blocks (and kitty placeholder
/// cells when it shows through them). Returns whether it left them blank.
pub fn draw_stale(s: &StalePicture, covered: bool, buf: &mut Buffer) -> bool {
    // Run 5, R5-5: a Sixel made for another cell never shows its half
    // blocks (another grid); with no pixels its cells stay blank.
    let blank = (s.pixels || s.cut || s.px.is_some()) && blank_under(&s.key.mode, covered);
    if blank {
        draw_blank(s.rect, buf);
    } else {
        draw_clipped(&s.enc, (s.key.cols, s.key.rows), s.rect, buf);
        if s.pixels {
            draw_placeholders(&s.enc, &s.key.mode, s.rect, buf);
        }
    }
    blank
}

/// The half-block cell of `enc` (made for `size` cells) at `(dx, dy)`
/// from its top-left corner; `None` outside it.
fn cell_at(enc: &Encoded, size: (u16, u16), dx: u16, dy: u16) -> Option<&HalfCell> {
    if dx >= size.0 || dy >= size.1 {
        return None;
    }
    enc.cells
        .get(usize::from(dy) * usize::from(size.0) + usize::from(dx))
}

/// Draws the top-left `rect.width × rect.height` cells of `enc`'s half
/// blocks, made for `size` (`cols × rows`) cells, into `buf` at `rect`,
/// one for one (R6, R11: an older picture is cropped, not scaled).
pub fn draw_clipped(enc: &Encoded, size: (u16, u16), rect: Rect, buf: &mut Buffer) {
    for dy in 0..rect.height {
        for dx in 0..rect.width {
            let Some(c) = cell_at(enc, size, dx, dy) else {
                continue;
            };
            if let Some(cell) = buf.cell_mut(Position::new(rect.x + dx, rect.y + dy)) {
                cell.set_char(c.symbol).set_fg(c.fg).set_bg(c.bg);
            }
        }
    }
}

/// Fills the cells of `area` to the right of a page picture with the
/// page's background (renderer audit run 3, S6): while a page is rendered
/// again for a wider pane, the strip the old picture leaves is then the
/// page going on, not a blank (theme-coloured) gap. The picture is drawn
/// at `at` and shows the first `shown` source columns of `page`.
///
/// The colour is the one most of the page's right edge has over the
/// **whole** page ([`edge_colour`]; run 4, R4-2: the last drawn column of
/// a stand-in a few rows tall crossed a coloured block of the page, and
/// the strip took that block's colour). When no colour has a clear
/// majority there, nothing is drawn: the strip keeps the theme's
/// background. Nothing is drawn without colours (shades) or when the
/// picture reaches the area's edge.
pub fn fill_beside(
    page: &PixelPage,
    shown: u32,
    mode: &ImageMode,
    at: Rect,
    area: Rect,
    buf: &mut Buffer,
) {
    let strip = Rect {
        x: at.right(),
        width: area.right().saturating_sub(at.right()),
        ..at
    }
    .intersection(area);
    if strip.is_empty() || at.width == 0 || mode.depth == Depth::None {
        return;
    }
    let Some([r, g, b]) = edge_colour(page, shown, mode.bg) else {
        return;
    };
    let colour = halfblocks::color_at(crate::theme::color::Rgb(r, g, b), mode.depth);
    for y in strip.top()..strip.bottom() {
        for x in strip.left()..strip.right() {
            if let Some(cell) = buf.cell_mut(Position::new(x, y)) {
                cell.set_char(' ').set_bg(colour);
            }
        }
    }
}

/// Rows of a page's edge [`edge_colour`] looks at, at most (evenly
/// spread): a bound on the work of a frame.
const EDGE_SAMPLES: u32 = 4096;

/// The page's background as its right edge shows it: the colour (over
/// `bg`, for transparency) of most pixels of source column `shown - 1`,
/// from the page's top to its bottom; `None` when no colour covers more
/// than half of that edge (there is no one background to go on with).
pub fn edge_colour(page: &PixelPage, shown: u32, bg: [u8; 3]) -> Option<[u8; 3]> {
    let x = shown.min(page.width).checked_sub(1)?;
    let step = page.height.div_ceil(EDGE_SAMPLES).max(1);
    let row = page.width as usize * 4;
    let mut seen: HashMap<[u8; 3], u32> = HashMap::new();
    let mut total = 0u32;
    for y in (0..page.height).step_by(step as usize) {
        let at = y as usize * row + x as usize * 4;
        let Some(&[r, g, b, a]) = page.rgba.get(at..at + 4) else {
            break;
        };
        let mix = |c: u8, under: u8| -> u8 {
            let a = u16::from(a);
            ((u16::from(c) * a + u16::from(under) * (255 - a) + 127) / 255) as u8
        };
        *seen
            .entry([mix(r, bg[0]), mix(g, bg[1]), mix(b, bg[2])])
            .or_default() += 1;
        total += 1;
    }
    // Ties go to the smallest value: the same strip every frame.
    let (rgb, n) = seen
        .into_iter()
        .max_by_key(|&(c, n)| (n, std::cmp::Reverse(c)))?;
    (n * 2 > total).then_some(rgb)
}

/// Over the half blocks [`draw_clipped`] wrote at `rect`: the placeholder
/// cells that show `enc`'s kitty picture there, when `mode` shows pictures
/// that way ([`ImageMode::kitty_placeholders`]). The half blocks'
/// background stays, so a terminal that never got the picture still shows
/// a coarse one.
pub fn draw_placeholders(enc: &Encoded, mode: &ImageMode, rect: Rect, buf: &mut Buffer) {
    if let Some(id) = enc.kitty_id.filter(|_| mode.kitty_placeholders()) {
        placeholder::draw(id, rect, buf);
    }
}

/// How far a dimmed half block goes towards the background, in percent.
const DIM_PERCENT: u16 = 60;

/// The half-block cells of every placement inside `area`, with their
/// colours, taken before a backdrop dims the screen ([`dim_half_blocks`]).
pub fn save_half_blocks(
    placements: &[ImagePlacement],
    area: Rect,
    buf: &Buffer,
) -> Vec<(Position, ratatui::style::Color, ratatui::style::Color)> {
    let mut out = Vec::new();
    for p in placements {
        let rect = match (&p.stale, p.ready) {
            (_, true) => p.rect,
            (Some(s), false) => s.rect,
            (None, false) => continue,
        };
        let rect = rect.intersection(area);
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                let at = Position::new(x, y);
                let ours =
                    |c: &&ratatui::buffer::Cell| c.symbol() == "▀" || placeholder::is(c.symbol());
                if let Some(c) = buf.cell(at).filter(ours) {
                    out.push((at, c.fg, c.bg));
                }
            }
        }
    }
    out
}

/// After the backdrop dimmed the screen: gives every saved half block
/// that `dimmed` says is under it **both** its colours back, each moved
/// the same way towards the theme background, so a dimmed picture is an
/// evenly darker picture (audit D5). `depth` and `light` are the theme's.
pub fn dim_half_blocks(
    saved: &[(Position, ratatui::style::Color, ratatui::style::Color)],
    buf: &mut Buffer,
    theme_bg: ratatui::style::Color,
    depth: Depth,
    light: bool,
    dimmed: impl Fn(Position) -> bool,
) {
    // A placeholder's foreground is its picture's id, not a colour: it is
    // put back as it was (the picture stays undimmed under the backdrop).
    for &(at, fg, bg) in saved {
        if let Some(cell) = buf.cell_mut(at).filter(|c| placeholder::is(c.symbol())) {
            cell.set_fg(fg).set_bg(bg);
        }
    }
    if depth == Depth::None {
        // Shades carry no colour; the backdrop changes nothing there.
        return;
    }
    let under = rgb_of(theme_bg, light);
    let dim = |c: ratatui::style::Color| {
        let c = rgb_of(c, light);
        let mix = |a: u8, b: u8| {
            let v = u16::from(a) * (100 - DIM_PERCENT) + u16::from(b) * DIM_PERCENT;
            ((v + 50) / 100) as u8
        };
        let rgb = crate::theme::color::Rgb(
            mix(c[0], under[0]),
            mix(c[1], under[1]),
            mix(c[2], under[2]),
        );
        halfblocks::color_at(rgb, depth)
    };
    for &(at, fg, bg) in saved {
        if !dimmed(at) {
            continue;
        }
        if let Some(cell) = buf.cell_mut(at).filter(|c| c.symbol() == "▀") {
            cell.set_fg(dim(fg)).set_bg(dim(bg));
        }
    }
}

/// After a frame is drawn: which placements get no pixels because
/// something covers them ([`mark_occluded`], and any overlay box in
/// `overlays` that intersects them), and the fingerprint of the cells
/// under the Sixel and iTerm2 pictures that stay
/// ([`ImagePlacement::under`]).
pub fn settle(
    placements: &mut [ImagePlacement],
    overlays: &[Rect],
    buf: &Buffer,
    store: &ImageStore,
) {
    use std::hash::{Hash, Hasher};
    mark_occluded(placements, buf, store);
    for p in placements.iter_mut() {
        let rect = match (&p.stale, p.ready) {
            (_, true) => p.rect,
            (Some(s), false) => s.rect,
            (None, false) => continue,
        };
        // An overlay's box may hold cells that look like the picture's
        // (a blank shade): its rect decides, whatever the glyphs say.
        if overlays.iter().any(|o| o.intersects(rect)) {
            p.occluded = true;
        }
        let erasable = p.key.mode.builtin_pixels()
            && matches!(
                p.key.mode.protocol,
                GraphicsProtocol::Sixel | GraphicsProtocol::Iterm2
            );
        p.under = 0;
        if p.occluded || !erasable {
            continue;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                if let Some(c) = buf.cell(Position::new(x, y)) {
                    c.symbol().hash(&mut h);
                    c.fg.hash(&mut h);
                    c.bg.hash(&mut h);
                    c.modifier.hash(&mut h);
                }
            }
        }
        // Never 0, which means "not tracked".
        p.under = h.finish() | 1;
    }
}

/// Marks placements whose cells were drawn over after the pane (an
/// overlay, a toast): the frame's cells no longer hold the half blocks the
/// pane wrote. Pixels are not drawn over those until they are uncovered.
pub fn mark_occluded(placements: &mut [ImagePlacement], buf: &Buffer, store: &ImageStore) {
    for p in placements.iter_mut() {
        // What the pane drew: the encoding itself, or the older one
        // standing in for it.
        let (enc, size, rect, placeholders) = match (&p.stale, p.ready) {
            (_, true) => match store.get(&p.key) {
                Some(enc) => (
                    enc,
                    (p.rect.width, p.rect.height),
                    p.rect,
                    p.key.mode.kitty_placeholders(),
                ),
                None => continue,
            },
            (Some(s), false) => (
                &s.enc,
                (s.key.cols, s.key.rows),
                s.rect,
                s.pixels && s.key.mode.kitty_placeholders(),
            ),
            (None, false) => continue,
        };
        let placeholders = placeholders && enc.kitty_id.is_some();
        let blank = p.blank;
        let covered = |dx: u16, dy: u16| {
            let cell = buf.cell(Position::new(rect.x + dx, rect.y + dy));
            if blank {
                return cell.is_none_or(|cell| cell.symbol() != " ");
            }
            if placeholders && dx < placeholder::MAX_SIDE && dy < placeholder::MAX_SIDE {
                return cell.is_none_or(|cell| !placeholder::is(cell.symbol()));
            }
            let Some(c) = cell_at(enc, size, dx, dy) else {
                return true;
            };
            let mut b = [0u8; 4];
            cell.is_none_or(|cell| cell.symbol() != c.symbol.encode_utf8(&mut b))
        };
        p.occluded = (0..rect.height).any(|dy| (0..rect.width).any(|dx| covered(dx, dy)));
    }
}

/// Scales and encodes `page` for `key` (blocking: the encode job runs it
/// on tokio's blocking pool); a page screenshot's slice is cut out first
/// ([`ImageKey::crop`]).
pub fn encode(page: &PixelPage, key: &ImageKey) -> Encoded {
    match (key.crop, key.clip) {
        (None, None) => encode_whole(page, key),
        (rows, clip) => {
            let (top, height) = rows.unwrap_or((0, page.height));
            encode_whole(&crop(page, top, height, clip), key)
        }
    }
}

/// Rows `top..top + height` of `page` (clamped to it; at least one row),
/// and of those only the `clip = (left, width)` columns (clamped to it; at
/// least one; `None`: all).
pub fn crop(page: &PixelPage, top: u32, height: u32, clip: Option<(u32, u32)>) -> PixelPage {
    let top = top.min(page.height.saturating_sub(1));
    let height = height.clamp(1, page.height.saturating_sub(top).max(1));
    let row = page.width as usize * 4;
    let start = top as usize * row;
    let end = start + height as usize * row;
    let rows = page.rgba.get(start..end).unwrap_or_default();
    let (left, width) = clip.map_or((0, page.width), |(x, w)| {
        let x = x.min(page.width.saturating_sub(1));
        (x, w.clamp(1, page.width.saturating_sub(x).max(1)))
    });
    let rgba = if width == page.width || row == 0 {
        rows.to_vec()
    } else {
        let (from, to) = (left as usize * 4, (left + width) as usize * 4);
        rows.chunks_exact(row)
            .flat_map(|r| r.get(from..to).unwrap_or_default())
            .copied()
            .collect()
    };
    let width = if row == 0 { page.width } else { width };
    let height = u32::try_from(rgba.len() / (width as usize * 4).max(1)).unwrap_or(0);
    PixelPage {
        id: page.id,
        width,
        height,
        rgba,
        format: page.format,
        source: page.source,
        text_not_drawn: page.text_not_drawn,
        page: page.page,
    }
}

/// How a page screenshot sits in an area: the cells it spans and the
/// source rows of its visible slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageView {
    /// Width in cells (the area's, or less for a page narrower than it).
    pub cols: u16,
    /// Visible rows.
    pub rows: u16,
    /// Rows the whole page spans at this width.
    pub total_rows: u32,
    /// The first visible row (`top` clamped so the view stays full).
    pub top: u32,
    /// `(top, height)` of the visible slice in source pixels.
    pub crop: (u32, u32),
    /// The source columns shown, `(left, width)` ([`page_clip_at`], or a page
    /// wider than its viewport panned to `left`, run 5 R5-1; `None`: all
    /// of them).
    pub clip: Option<(u32, u32)>,
    /// Columns the whole page spans at this scale (more than `cols` for a
    /// page wider than the area: it pans).
    pub total_cols: u32,
    /// The first visible column (`left` clamped so the view stays full).
    pub left: u32,
}

impl PageView {
    /// Rows the view can still scroll down.
    pub fn max_top(&self) -> u32 {
        self.total_rows.saturating_sub(u32::from(self.rows))
    }

    /// Columns the view can still pan right (R5-1).
    pub fn max_left(&self) -> u32 {
        self.total_cols.saturating_sub(u32::from(self.cols))
    }
}

/// A `w × h` page screenshot shown from row `top` in `area` cells: drawn at
/// the area's width (never wider than its natural size), scrolled, never
/// fitted to the height. (Drawing uses [`page_view_at`], which knows the
/// viewport's width and the pan; this is its case for a page its
/// viewport's width, kept for the tests.)
#[cfg(test)]
pub fn page_view(w: u32, h: u32, area: (u16, u16), mode: &ImageMode, top: u32) -> PageView {
    page_view_at(w, h, 0, area, mode, top, 0)
}

/// `page_view` of a page laid out `view_w` source pixels wide (its
/// viewport; 0: `w`) and captured `w` wide, shown from column `left` (run
/// 5, R5-1). The viewport is drawn at the area's width, as a page that is
/// its viewport's width is; what lies beyond it is the same scale and is
/// reached by panning (`left`), never squeezed into the area.
pub fn page_view_at(
    w: u32,
    h: u32,
    view_w: u32,
    area: (u16, u16),
    mode: &ImageMode,
    top: u32,
    left: u32,
) -> PageView {
    let (cw, ch) = mode.cell_px();
    let (w, h) = (w.max(1), h.max(1));
    let view = match view_w {
        0 => w,
        v => v.min(w),
    };
    let natural = u16::try_from(view.div_ceil(cw)).unwrap_or(u16::MAX);
    let view_cols = area.0.min(natural).max(1);
    // Screen pixels per source pixel.
    let s = f64::from(u32::from(view_cols) * cw) / f64::from(view);
    // Columns the whole width spans, in whole numbers (a page its
    // viewport's width spans exactly `view_cols`).
    let span = |px: u32| u64::from(px) * u64::from(view_cols);
    let total_cols = u32::try_from(span(w).div_ceil(u64::from(view))).unwrap_or(u32::MAX);
    let cols = u16::try_from(total_cols)
        .unwrap_or(u16::MAX)
        .min(area.0)
        .max(1);
    let left = left.min(total_cols.saturating_sub(u32::from(cols)));
    // Source column of a cell column: `c × view / view_cols`.
    let col_px = |c: u32| u64::from(c) * u64::from(view);
    let at = |c: u32| u32::try_from(col_px(c) / u64::from(view_cols)).unwrap_or(u32::MAX);
    let x = at(left).min(w - 1);
    let x_end = u32::try_from(col_px(left + u32::from(cols)).div_ceil(u64::from(view_cols)))
        .unwrap_or(u32::MAX)
        .clamp(x + 1, w);
    let clip = (x > 0 || x_end < w).then_some((x, x_end - x));
    let total = (f64::from(h) * s / f64::from(ch)).ceil().max(1.0);
    // At most u32::MAX by the clamp; source heights are far below it.
    let total_rows = total.min(f64::from(u32::MAX)) as u32;
    let rows = u16::try_from(total_rows)
        .unwrap_or(u16::MAX)
        .min(area.1)
        .max(1);
    let top = top.min(total_rows.saturating_sub(u32::from(rows)));
    let px = |r: u32| (f64::from(r) * f64::from(ch) / s).floor();
    let y = (px(top) as u32).min(h - 1);
    let end = (px(top + u32::from(rows)).ceil() as u32).clamp(y + 1, h);
    PageView {
        cols,
        rows,
        total_rows,
        top,
        crop: (y, end - y),
        clip,
        total_cols,
        left,
    }
}

/// [`page_view`] for a page that is being rendered again for this width
/// (R6, R11): a page wider than the area is not scaled down to it but
/// shown pixel for pixel, its left `area` columns (`clip`), so the text
/// keeps its size and shape until the new render replaces it. A page
/// that fits is shown as [`page_view`] shows it. (Drawing uses
/// [`page_clip_at`]; kept for the tests.)
#[cfg(test)]
pub fn page_clip(w: u32, h: u32, area: (u16, u16), mode: &ImageMode, top: u32) -> PageView {
    page_clip_at(w, h, 0, area, mode, top, 0)
}

/// `page_clip` of a page laid out `view_w` pixels wide (0: `w`), panned
/// to column `left` ([`page_view_at`], R5-1): a viewport wider than the
/// area is drawn pixel for pixel and the rest of the page is panned to.
pub fn page_clip_at(
    w: u32,
    h: u32,
    view_w: u32,
    area: (u16, u16),
    mode: &ImageMode,
    top: u32,
    left: u32,
) -> PageView {
    let (cw, _) = mode.cell_px();
    let shown = u32::from(area.0.max(1)) * cw;
    let view = match view_w {
        0 => w,
        v => v.min(w),
    };
    if view <= shown {
        return page_view_at(w, h, view_w, area, mode, top, left);
    }
    // A viewport exactly the area's pixels wide is drawn at scale 1.
    page_view_at(w, h, shown, area, mode, top, left)
}

/// [`encode`] of a whole picture.
fn encode_whole(page: &PixelPage, key: &ImageKey) -> Encoded {
    let cells = halfblocks::encode(page, key);
    #[cfg(feature = "render-ratatui-image")]
    if key.mode.backend == ImageBackend::RatatuiImage {
        return Encoded {
            cells,
            escape: None,
            kitty_id: None,
            pixels: None,
            proto: rimage::encode(page, key),
        };
    }
    let mut pixels = None;
    let (escape, kitty_id) = if key.mode.backend == ImageBackend::Builtin {
        match key.mode.protocol {
            GraphicsProtocol::Halfblocks => (None, None),
            GraphicsProtocol::Kitty => {
                let (w, h, rgb) = pixels_rgb(page, key);
                let (cols, rows, tmux) = (key.cols, key.rows, key.mode.tmux);
                if key.mode.placeholders {
                    let id = placeholder::next_id();
                    let seq = kitty::encode_virtual(&rgb, w, h, cols, rows, id, tmux);
                    (Some(seq), Some(id))
                } else {
                    let id = kitty::next_id();
                    let seq = kitty::encode(&rgb, w, h, cols, rows, id, tmux);
                    (Some(seq), Some(id))
                }
            }
            GraphicsProtocol::Iterm2 => {
                let (w, h, rgb) = pixels_rgb(page, key);
                let seq = iterm2::encode(&rgb, w, h, key.cols, key.rows, key.mode.tmux);
                if seq.is_some() && u64::from(w) * u64::from(h) <= KEEP_PIXELS {
                    pixels = Some(Pixels { w, h, rgb });
                }
                (seq, None)
            }
            GraphicsProtocol::Sixel => {
                let (w, h, mut rgb) = pixels_rgb(page, key);
                // Inside tmux only whole bands are sent, so the picture
                // never takes a cell row more than its rect.
                let h = sixel::rows_shown(h, key.mode.tmux);
                rgb.truncate(w as usize * h as usize * 3);
                (Some(sixel::encode(&rgb, w, h)), None)
            }
        }
    } else {
        (None, None)
    };
    Encoded {
        cells,
        escape,
        kitty_id,
        pixels,
        #[cfg(feature = "render-ratatui-image")]
        proto: None,
    }
}

/// The pixel size a pixel protocol gets for `key`: the cells' pixels,
/// capped at [`MAX_ENCODE_SIDE`] (aspect kept).
pub fn target_px(key: &ImageKey) -> (u32, u32) {
    let (cw, ch) = key.mode.cell_px();
    let w = u32::from(key.cols.max(1)) * cw;
    let h = u32::from(key.rows.max(1)) * ch;
    if w <= MAX_ENCODE_SIDE && h <= MAX_ENCODE_SIDE {
        return (w, h);
    }
    hexe_core::render::image::scaled(w, h, MAX_ENCODE_SIDE)
}

/// The pixels of `key`'s encoding ([`target_px`]) under its top-left
/// `cols × rows` cells (at most the whole: the casts are exact; at least
/// one pixel each way).
fn part_px(key: &ImageKey, cols: u16, rows: u16) -> (u32, u32) {
    let (pw, ph) = target_px(key);
    let part = |px: u32, n: u16, of: u16| {
        let n = u64::from(n.min(of));
        (u64::from(px) * n / u64::from(of.max(1))).max(1) as u32
    };
    (part(pw, cols, key.cols), part(ph, rows, key.rows))
}

/// `page` scaled to [`target_px`] and composited onto the background, as
/// RGB.
fn pixels_rgb(page: &PixelPage, key: &ImageKey) -> (u32, u32, Vec<u8>) {
    let (w, h) = target_px(key);
    (w, h, halfblocks::scaled_rgb(page, w, h, key.mode.bg))
}

/// Encodes every placement of `hits` the store lacks, synchronously (what
/// the engine's encode jobs do), for snapshots of whole frames.
#[cfg(test)]
pub(crate) fn encode_all(store: &mut ImageStore, hits: &crate::hit::HitMap) {
    for p in hits.images().iter().filter(|p| p.wanted()) {
        if let Some(page) = p.source.page() {
            store.start(p.key);
            store.finish(p.key, Some(Arc::new(encode(page, &p.key))));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
