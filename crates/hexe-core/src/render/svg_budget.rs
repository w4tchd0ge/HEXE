//! The work and memory budget of rasterising an SVG (R3 QA): an upper
//! bound, computed from the converted `usvg` tree before `resvg` runs, of
//! how many pixel operations the render does and how many bytes of
//! layers, pattern tiles, masks and filter results are alive at once.
//!
//! `resvg` has no limits of its own beyond clamping a layer to 5 × the
//! canvas on each axis. A few hundred bytes of SVG can otherwise ask for:
//!
//! - `feMorphology radius="1000"`: `(2r+1)²` reads per pixel (hours);
//! - `feTurbulence numOctaves="1e9"`: a noise loop per octave per pixel;
//! - `feConvolveMatrix` with a 1000 × 1000 kernel;
//! - a filter with thousands of primitives, each result a layer-sized
//!   pixmap that is kept until the filter ends (gigabytes);
//! - 128 nested `opacity` groups, each holding a 5 × 5 canvas layer;
//! - a `<pattern>` tile scaled to 20 000 × 20 000 px (1.6 GB, allocated
//!   for every path it fills, and again inside nested patterns);
//! - `stroke-dasharray="0.001"` on long paths (a million dashes each).
//!
//! The estimate mirrors `resvg`'s own sizing (see `resvg::render`) and
//! errs high: positions are ignored, every primitive is charged the whole
//! layer, and costs saturate. Over either budget the SVG is not drawn and
//! the user gets a one-line reason (the source view still works).

use resvg::tiny_skia::{NonZeroRect, Rect, Transform};
use resvg::usvg::{self, filter::Kind, Group, Node, Paint};

/// Most pixel operations one rasterisation may cost (about a second of
/// CPU on a slow core).
pub const MAX_SVG_WORK: u64 = 1 << 29;

/// Most bytes of intermediate pixmaps alive at once.
pub const MAX_SVG_LIVE_BYTES: u64 = 256 * 1024 * 1024;

/// Deepest pattern / mask / clip / filter-image nesting walked.
const MAX_NESTING: usize = 64;

/// Why the budget refused an SVG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    /// Too many pixel operations.
    Work,
    /// Too many bytes alive at once.
    Memory,
}

/// A pixmap's size in pixels (`w × h`, both at least 1).
#[derive(Debug, Clone, Copy)]
struct Px {
    w: u64,
    h: u64,
}

impl Px {
    fn area(self) -> u64 {
        self.w.saturating_mul(self.h)
    }
    fn bytes(self) -> u64 {
        self.area().saturating_mul(4)
    }
}

struct Walk {
    /// The canvas, for the layer clamp (5 × each side).
    canvas: Px,
    work: u64,
    live: u64,
    over: Option<Over>,
}

/// Checks `tree` rasterised with `root` (the fit-box scale) onto a
/// `width × height` canvas against [`MAX_SVG_WORK`] and
/// [`MAX_SVG_LIVE_BYTES`].
pub fn check(tree: &usvg::Tree, root: Transform, width: u32, height: u32) -> Result<(), Over> {
    let canvas = Px {
        w: u64::from(width.max(1)),
        h: u64::from(height.max(1)),
    };
    let mut w = Walk {
        canvas,
        work: 0,
        live: 0,
        over: None,
    };
    w.alloc(canvas);
    w.add(canvas.area());
    w.group_children(tree.root(), root, canvas, 0);
    match w.over {
        Some(o) => Err(o),
        None => Ok(()),
    }
}

/// `(w, h)` of `r`'s axis-aligned box under `ts` (0 when degenerate).
fn dev_size(r: Rect, ts: Transform) -> (f64, f64) {
    match r.transform(ts) {
        Some(b) => (f64::from(b.width()), f64::from(b.height())),
        None => (0.0, 0.0),
    }
}

fn dev_size_nz(r: NonZeroRect, ts: Transform) -> (f64, f64) {
    dev_size(r.to_rect(), ts)
}

/// `v` as whole pixels, at most `cap`.
fn px_len(v: f64, cap: u64) -> u64 {
    if !v.is_finite() || v <= 0.0 {
        return 0;
    }
    let v = v.ceil();
    if v >= cap as f64 {
        cap
    } else {
        v as u64
    }
}

/// The larger scale factor of `ts` (finite, at least 0).
fn scale_of(ts: Transform) -> (f64, f64) {
    let (sx, sy) = ts.get_scale();
    let f = |v: f32| {
        let v = f64::from(v);
        if v.is_finite() {
            v.abs()
        } else {
            f64::MAX
        }
    };
    (f(sx), f(sy))
}

impl Walk {
    fn add(&mut self, ops: u64) {
        self.work = self.work.saturating_add(ops);
        if self.work > MAX_SVG_WORK {
            self.over.get_or_insert(Over::Work);
        }
    }

    fn alloc(&mut self, px: Px) {
        self.live = self.live.saturating_add(px.bytes());
        if self.live > MAX_SVG_LIVE_BYTES {
            self.over.get_or_insert(Over::Memory);
        }
    }

    fn free(&mut self, px: Px) {
        self.live = self.live.saturating_sub(px.bytes());
    }

    fn done(&self) -> bool {
        self.over.is_some()
    }

    /// The size of the layer `resvg` allocates for an isolated group whose
    /// layer box is `bbox` under `ts` (+2 px a side, clamped to 5 × the
    /// canvas per axis; a filtered group's box is rotation-free, so its
    /// clamp is allowed to be up to √2 larger: 8 ×).
    fn layer(&self, bbox: NonZeroRect, ts: Transform, filtered: bool) -> Px {
        let k = if filtered { 8 } else { 5 };
        let (cw, ch) = (
            self.canvas.w.saturating_mul(k),
            self.canvas.h.saturating_mul(k),
        );
        let (w, h) = dev_size_nz(bbox, ts);
        Px {
            w: px_len(w + 4.0, cw).max(1),
            h: px_len(h + 4.0, ch).max(1),
        }
    }

    fn group_children(&mut self, g: &Group, ts: Transform, target: Px, depth: usize) {
        for child in g.children() {
            if self.done() {
                return;
            }
            self.node(child, ts, target, depth);
        }
    }

    fn node(&mut self, n: &Node, ts: Transform, target: Px, depth: usize) {
        match n {
            Node::Group(g) => self.group(g, ts, target, depth),
            Node::Path(p) => self.path(p, ts, target, depth),
            Node::Image(i) => self.image(i, ts, target),
            // No `text` feature: text draws nothing.
            Node::Text(_) => {}
        }
    }

    fn group(&mut self, g: &Group, ts: Transform, target: Px, depth: usize) {
        let ts = ts.pre_concat(g.transform());
        if !g.should_isolate() {
            self.group_children(g, ts, target, depth);
            return;
        }
        if depth > MAX_NESTING {
            self.over.get_or_insert(Over::Work);
            return;
        }
        let filtered = !g.filters().is_empty();
        let layer = self.layer(g.layer_bounding_box(), ts, filtered);
        self.alloc(layer);
        // Allocation, the composite back, and the paint of its content.
        self.add(layer.area().saturating_mul(2));
        self.group_children(g, ts, layer, depth + 1);
        for f in g.filters() {
            self.filter(f, ts, layer, depth);
        }
        if let Some(c) = g.clip_path() {
            self.clip(c, ts, layer, depth);
        }
        if let Some(m) = g.mask() {
            self.mask(m, ts, layer, depth);
        }
        self.free(layer);
    }

    fn clip(&mut self, c: &usvg::ClipPath, ts: Transform, layer: Px, depth: usize) {
        if depth > MAX_NESTING {
            self.over.get_or_insert(Over::Work);
            return;
        }
        self.alloc(layer);
        self.add(layer.area().saturating_mul(2));
        let ts = ts.pre_concat(c.transform());
        self.group_children(c.root(), ts, layer, depth + 1);
        if let Some(inner) = c.clip_path() {
            self.clip(inner, ts, layer, depth + 1);
        }
        self.free(layer);
    }

    fn mask(&mut self, m: &usvg::Mask, ts: Transform, layer: Px, depth: usize) {
        if depth > MAX_NESTING {
            self.over.get_or_insert(Over::Work);
            return;
        }
        self.alloc(layer);
        self.add(layer.area().saturating_mul(3));
        if let Some(inner) = m.mask() {
            self.mask(inner, ts, layer, depth + 1);
        }
        self.group_children(m.root(), ts, layer, depth + 1);
        self.free(layer);
    }

    fn filter(&mut self, f: &usvg::filter::Filter, ts: Transform, layer: Px, depth: usize) {
        let region = layer;
        let a = region.area();
        // The cropped source copy.
        self.alloc(region);
        let mut held = 1u64;
        let (sx, sy) = scale_of(ts);
        for p in f.primitives() {
            if self.done() {
                break;
            }
            let factor: u64 = match p.kind() {
                Kind::Morphology(m) => {
                    let r = |v: f32, s: f64, max: u64| {
                        px_len(f64::from(v) * s, max.saturating_sub(1))
                            .saturating_mul(2)
                            .saturating_add(1)
                    };
                    r(m.radius_x().get(), sx, region.w)
                        .saturating_mul(r(m.radius_y().get(), sy, region.h))
                        .saturating_add(2)
                }
                Kind::ConvolveMatrix(c) => u64::from(c.matrix().columns())
                    .saturating_mul(u64::from(c.matrix().rows()))
                    .saturating_add(2),
                Kind::Turbulence(t) => u64::from(t.num_octaves())
                    .saturating_mul(16)
                    .saturating_add(4),
                Kind::GaussianBlur(b) => {
                    blur_ok(
                        &mut self.over,
                        b.std_dev_x().get(),
                        b.std_dev_y().get(),
                        sx,
                        sy,
                    );
                    16
                }
                Kind::DropShadow(d) => {
                    blur_ok(
                        &mut self.over,
                        d.std_dev_x().get(),
                        d.std_dev_y().get(),
                        sx,
                        sy,
                    );
                    16
                }
                Kind::DiffuseLighting(_) | Kind::SpecularLighting(_) => 16,
                Kind::DisplacementMap(_) => 8,
                Kind::Image(i) => {
                    if depth > MAX_NESTING {
                        self.over.get_or_insert(Over::Work);
                        return;
                    }
                    self.group_children(i.root(), ts, region, depth + 1);
                    2
                }
                _ => 4,
            };
            self.add(a.saturating_mul(factor));
            // Every result is kept until the filter is done, and most
            // primitives use a scratch copy of their input.
            self.alloc(region);
            held += 1;
        }
        for _ in 0..held {
            self.free(region);
        }
    }

    fn path(&mut self, p: &usvg::Path, ts: Transform, target: Px, depth: usize) {
        if !p.is_visible() {
            return;
        }
        let segs = p.data().len() as u64;
        let fill_area = {
            let (w, h) = dev_size(p.bounding_box(), ts);
            px_len(w + 2.0, target.w).saturating_mul(px_len(h + 2.0, target.h))
        };
        if let Some(f) = p.fill() {
            self.add(fill_area.saturating_add(segs.saturating_mul(4)));
            self.paint(f.paint(), ts, target, depth);
        }
        if let Some(s) = p.stroke() {
            let (w, h) = dev_size(p.stroke_bounding_box(), ts);
            let area = px_len(w + 2.0, target.w).saturating_mul(px_len(h + 2.0, target.h));
            let mut ops = area.saturating_add(segs.saturating_mul(16));
            if let Some(dashes) = s.dasharray() {
                ops = ops.saturating_add(dash_count(p.data(), dashes).saturating_mul(64));
            }
            self.add(ops);
            self.paint(s.paint(), ts, target, depth);
        }
    }

    fn paint(&mut self, paint: &Paint, ts: Transform, _target: Px, depth: usize) {
        let Paint::Pattern(pat) = paint else { return };
        if depth > MAX_NESTING {
            self.over.get_or_insert(Over::Work);
            return;
        }
        // `resvg::path::render_pattern_pixmap`: the tile at the path's
        // scale, rendered for every use.
        let (sx, sy) = scale_of(ts.pre_concat(pat.transform()));
        let r = pat.rect();
        let w = f64::from(r.width()) * sx;
        let h = f64::from(r.height()) * sy;
        // Over i32 / 4 a row, tiny-skia refuses to allocate (nothing is
        // drawn); short of that it allocates whatever was asked.
        let cap = u64::from(u32::MAX);
        let tile = Px {
            w: px_len(w, cap).max(1),
            h: px_len(h, cap).max(1),
        };
        self.alloc(tile);
        self.add(tile.area());
        if !self.done() {
            let inner = Transform::from_scale(sx as f32, sy as f32);
            self.group_children(pat.root(), inner, tile, depth + 1);
        }
        self.free(tile);
    }

    fn image(&mut self, i: &usvg::Image, ts: Transform, target: Px) {
        if !i.is_visible() {
            return;
        }
        let s = i.size();
        // Decoded at its own size, then drawn.
        let own = Px {
            w: px_len(f64::from(s.width()), u64::from(u32::MAX)).max(1),
            h: px_len(f64::from(s.height()), u64::from(u32::MAX)).max(1),
        };
        self.alloc(own);
        let (w, h) = dev_size(i.bounding_box(), ts);
        let drawn = px_len(w + 2.0, target.w).saturating_mul(px_len(h + 2.0, target.h));
        self.add(own.area().saturating_mul(4).saturating_add(drawn));
        self.free(own);
    }
}

/// Largest blur deviation in device pixels drawn. Far past any layer
/// (8 × 1024 px), so nothing real is refused; beyond about 1e9 resvg's
/// box blur overflows `i32` (a panic in debug builds, out-of-range box
/// sizes in release).
const MAX_BLUR_SIGMA: f64 = 100_000.0;

/// Marks `over` when a blur of `(dx, dy)` under scale `(sx, sy)` is past
/// [`MAX_BLUR_SIGMA`].
fn blur_ok(over: &mut Option<Over>, dx: f32, dy: f32, sx: f64, sy: f64) {
    let ok = |d: f32, s: f64| {
        let v = f64::from(d) * s;
        v.is_finite() && v <= MAX_BLUR_SIGMA
    };
    if !(ok(dx, sx) && ok(dy, sy)) {
        over.get_or_insert(Over::Work);
    }
}

/// Upper bound of the dashes `tiny-skia` makes for `path` with `dashes`:
/// the control polygon's length (never shorter than the curve) over the
/// pattern length, times the dashes per pattern; at most a million (its
/// own cap, past which it draws the stroke undashed).
fn dash_count(path: &resvg::tiny_skia::Path, dashes: &[f32]) -> u64 {
    const MAX: u64 = 1_000_000;
    let interval: f64 = dashes.iter().map(|d| f64::from(*d).abs()).sum();
    if !interval.is_finite() || interval <= 0.0 {
        return 0;
    }
    let pts = path.points();
    let mut len = 0.0f64;
    for w in pts.windows(2) {
        let dx = f64::from(w[1].x - w[0].x);
        let dy = f64::from(w[1].y - w[0].y);
        len += dx.hypot(dy);
    }
    if !len.is_finite() {
        return MAX;
    }
    let n = len * (dashes.len() / 2).max(1) as f64 / interval;
    px_len(n, MAX)
}
