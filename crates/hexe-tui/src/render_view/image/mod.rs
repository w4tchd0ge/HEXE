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
//! cells they covered, which it does because those cells change. A
//! placement covered by an overlay (menu, palette, toast) is not drawn
//! with pixels until it is uncovered ([`mark_occluded`]).
//!
//! Scaling and encoding run on tokio's blocking pool ([`encode`], via
//! `EngineHandle::encode_image`); a frame draws only what the
//! [`ImageStore`] already holds and records what it still needs.

pub mod halfblocks;
pub mod iterm2;
pub mod kitty;
pub mod layer;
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
    /// `ratatui-image`'s protocol, drawn as a widget.
    #[cfg(feature = "render-ratatui-image")]
    pub proto: Option<ratatui_image::protocol::Protocol>,
}

impl std::fmt::Debug for Encoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Encoded");
        d.field("cells", &self.cells.len())
            .field("escape", &self.escape.as_ref().map(Vec::len))
            .field("kitty_id", &self.kitty_id);
        #[cfg(feature = "render-ratatui-image")]
        d.field("proto", &self.proto.is_some());
        d.finish()
    }
}

impl Encoded {
    /// Approximate heap bytes.
    pub fn cost(&self) -> usize {
        self.cells.len() * std::mem::size_of::<HalfCell>()
            + self.escape.as_ref().map_or(0, Vec::len)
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
}

/// Encoded pictures, by key, bounded by [`STORE_BUDGET`]; plus which
/// pictures have an encode job running (one per picture at a time, so a
/// resize drag does not queue a job per size).
#[derive(Debug, Default)]
pub struct ImageStore {
    entries: HashMap<ImageKey, (Arc<Encoded>, u64)>,
    pending: HashMap<u64, ImageKey>,
    failed: std::collections::HashSet<ImageKey>,
    tick: u64,
    bytes: usize,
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
    pub fn is_pending(&self, id: u64) -> bool {
        self.pending.contains_key(&id)
    }

    /// Marks `key`'s job as running.
    pub fn start(&mut self, key: ImageKey) {
        self.pending.insert(key.id, key);
    }

    /// Takes a finished job's result (`None`: it failed); false if the
    /// store no longer waited for it (cleared meanwhile).
    pub fn finish(&mut self, key: ImageKey, enc: Option<Arc<Encoded>>) -> bool {
        if self.pending.get(&key.id) != Some(&key) {
            return false;
        }
        self.pending.remove(&key.id);
        let Some(enc) = enc else {
            self.failed.insert(key);
            return true;
        };
        self.tick += 1;
        self.bytes += enc.cost();
        if let Some((old, _)) = self.entries.insert(key, (enc, self.tick)) {
            self.bytes = self.bytes.saturating_sub(old.cost());
        }
        while self.bytes > STORE_BUDGET && self.entries.len() > 1 {
            let oldest = self
                .entries
                .iter()
                .filter(|(k, _)| **k != key)
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| *k);
            let Some(k) = oldest else { break };
            if let Some((e, _)) = self.entries.remove(&k) {
                self.bytes = self.bytes.saturating_sub(e.cost());
            }
        }
        true
    }

    /// Forgets everything (settings, theme or protocol changed); running
    /// jobs' results are dropped when they land.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.pending.clear();
        self.failed.clear();
        self.bytes = 0;
    }

    /// Encodings held.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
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
    /// The `Scaling the picture…` spinner frame ([`ScalingClock`]).
    pub spin: usize,
    /// An overlay is open: `ratatui-image` pictures are drawn as half
    /// blocks (its Sixel / iTerm2 escapes would paint over the overlay;
    /// the builtin layer holds its pixels back by itself).
    #[cfg_attr(not(feature = "render-ratatui-image"), allow(dead_code))]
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
    let cols = usize::from(rect.width);
    for (i, c) in enc.cells.iter().enumerate() {
        let (Ok(dx), Ok(dy)) = (
            u16::try_from(i % cols.max(1)),
            u16::try_from(i / cols.max(1)),
        ) else {
            break;
        };
        if dy >= rect.height {
            break;
        }
        if let Some(cell) = buf.cell_mut(Position::new(rect.x + dx, rect.y + dy)) {
            cell.set_char(c.symbol).set_fg(c.fg).set_bg(c.bg);
        }
    }
}

/// Marks placements whose cells were drawn over after the pane (an
/// overlay, a toast): the frame's cells no longer hold the half blocks the
/// pane wrote. Pixels are not drawn over those until they are uncovered.
pub fn mark_occluded(placements: &mut [ImagePlacement], buf: &Buffer, store: &ImageStore) {
    for p in placements.iter_mut().filter(|p| p.ready) {
        let Some(enc) = store.get(&p.key) else {
            continue;
        };
        let cols = usize::from(p.rect.width).max(1);
        p.occluded = enc.cells.iter().enumerate().any(|(i, c)| {
            let (Ok(dx), Ok(dy)) = (u16::try_from(i % cols), u16::try_from(i / cols)) else {
                return true;
            };
            let at = Position::new(p.rect.x + dx, p.rect.y + dy);
            let mut b = [0u8; 4];
            buf.cell(at)
                .is_none_or(|cell| cell.symbol() != c.symbol.encode_utf8(&mut b))
        });
    }
}

/// Scales and encodes `page` for `key` (blocking: the encode job runs it
/// on tokio's blocking pool); a page screenshot's slice is cut out first
/// ([`ImageKey::crop`]).
pub fn encode(page: &PixelPage, key: &ImageKey) -> Encoded {
    match key.crop {
        Some((top, height)) => encode_whole(&crop(page, top, height), key),
        None => encode_whole(page, key),
    }
}

/// Rows `top..top + height` of `page` (clamped to it; at least one row).
pub fn crop(page: &PixelPage, top: u32, height: u32) -> PixelPage {
    let top = top.min(page.height.saturating_sub(1));
    let height = height.clamp(1, page.height.saturating_sub(top).max(1));
    let row = page.width as usize * 4;
    let start = top as usize * row;
    let end = start + height as usize * row;
    let rgba = page.rgba.get(start..end).unwrap_or_default().to_vec();
    let height = u32::try_from(rgba.len() / row.max(1)).unwrap_or(0);
    PixelPage {
        id: page.id,
        width: page.width,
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
}

impl PageView {
    /// Rows the view can still scroll down.
    pub fn max_top(&self) -> u32 {
        self.total_rows.saturating_sub(u32::from(self.rows))
    }
}

/// A `w × h` page screenshot shown from row `top` in `area` cells: drawn at
/// the area's width (never wider than its natural size), scrolled, never
/// fitted to the height.
pub fn page_view(w: u32, h: u32, area: (u16, u16), mode: &ImageMode, top: u32) -> PageView {
    let (cw, ch) = mode.cell_px();
    let (w, h) = (w.max(1), h.max(1));
    let natural = u16::try_from(w.div_ceil(cw)).unwrap_or(u16::MAX);
    let cols = area.0.min(natural).max(1);
    // Screen pixels per source pixel.
    let s = f64::from(u32::from(cols) * cw) / f64::from(w);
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
    }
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
            proto: rimage::encode(page, key),
        };
    }
    let (escape, kitty_id) = if key.mode.backend == ImageBackend::Builtin {
        match key.mode.protocol {
            GraphicsProtocol::Halfblocks => (None, None),
            GraphicsProtocol::Kitty => {
                let (w, h, rgb) = pixels_rgb(page, key);
                let id = kitty::next_id();
                let seq = kitty::encode(&rgb, w, h, key.cols, key.rows, id, key.mode.tmux);
                (Some(seq), Some(id))
            }
            GraphicsProtocol::Iterm2 => {
                let (w, h, rgb) = pixels_rgb(page, key);
                (
                    iterm2::encode(&rgb, w, h, key.cols, key.rows, key.mode.tmux),
                    None,
                )
            }
            GraphicsProtocol::Sixel => {
                let (w, h, rgb) = pixels_rgb(page, key);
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
    for p in hits.images().iter().filter(|p| !p.ready) {
        if let Some(page) = p.source.page() {
            store.start(p.key);
            store.finish(p.key, Some(Arc::new(encode(page, &p.key))));
        }
    }
}

#[cfg(test)]
mod tests;
