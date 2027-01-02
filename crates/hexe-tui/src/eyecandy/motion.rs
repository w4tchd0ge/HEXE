//! Things that open and close move (`docs/ux/theme.md` §11.3): the left
//! panel slides, the quick menus roll out of the edge they hang on.
//!
//! One motion for all of them. A surface that opens and closes is a
//! [`Thing`]: it says where it is drawn ([`HitMap::opened`]), the app says
//! which are open, and every change of that starts a [`Moving`]. How it
//! moves is its [`Way`]; nothing else knows about the surface.
//!
//! A frame of a motion is a pure function of how far the thing is open
//! (0..=1) and of two plain frames, one with it and one without it. So a
//! toggle half way only turns the way round, and nothing jumps.
//!
//! **This is the one effect that moves characters.** Until it is over a
//! cell may show the symbol of another cell. It is still a post-pass over
//! the finished frame: the state, the tree and the hit map are the new ones
//! from the first frame on, and the last frame is the plain one. The cells
//! of a picture are never moved ([`blank`]) nor drawn over.

use std::time::{Duration, Instant};

use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

use crate::hit::HitMap;
use crate::shell::quick_menu::QuickKind;
use crate::shell::SEPARATOR;
use crate::theme::sign::{rgb_of, C};
use crate::theme::{Depth, Theme};

/// A surface that opens and closes with a motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Thing {
    /// The left panel with its edge.
    Panel,
    /// A quick menu.
    Menu(QuickKind),
    /// A small window to type or pick something in (`Overlay::is_entry`):
    /// it opens as a menu does. One that asks a question stays still.
    Entry,
}

/// How a thing comes in; it leaves the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// From the left edge of the screen; what is right of it gives way.
    Aside,
    /// Rolled down from its top edge, over the screen.
    Down,
    /// Rolled up from its bottom edge, over the screen.
    Up,
}

impl Thing {
    /// Every thing that moves.
    pub const ALL: [Thing; 5] = [
        Thing::Panel,
        Thing::Menu(QuickKind::Go),
        Thing::Menu(QuickKind::Mode),
        Thing::Menu(QuickKind::Space),
        Thing::Entry,
    ];

    /// How long it takes to open or close.
    pub const fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Thing::Panel => 320,
            Thing::Menu(_) | Thing::Entry => 220,
        })
    }

    fn way(self) -> Way {
        match self {
            Thing::Panel => Way::Aside,
            // It stands on the status line.
            Thing::Menu(QuickKind::Space) => Way::Up,
            Thing::Menu(QuickKind::Go | QuickKind::Mode) | Thing::Entry => Way::Down,
        }
    }

    /// It lies over the screen (and not beside the rest of it).
    pub fn floats(self) -> bool {
        self.way() != Way::Aside
    }
}

/// Time between two frames of a motion (60 fps): at 30 a panel crosses so
/// many columns a frame that no curve shows.
pub const FRAME: Duration = Duration::from_millis(16);

/// The curve of a motion, a CSS `cubic-bezier`: a short soft start, a quick
/// middle, a long landing (never back, never past the end).
const CURVE: [f32; 4] = [0.3, 0.0, 0.1, 1.0];

/// [`CURVE`] at `t`, both 0..=1.
pub(super) fn ease(t: f32) -> f32 {
    let [x1, y1, x2, y2] = CURVE;
    along_curve([x1, x2], t, [y1, y2])
}

/// The time at which [`ease`] reaches `y`, both 0..=1.
pub(super) fn ease_reaches(y: f32) -> f32 {
    let [x1, y1, x2, y2] = CURVE;
    along_curve([y1, y2], y, [x1, x2])
}

/// The `to` side of the curve where its `from` side is at `v`.
fn along_curve(from: [f32; 2], v: f32, to: [f32; 2]) -> f32 {
    let side = |[a, b]: [f32; 2], s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    // Both sides grow with s: halve to the s of this v.
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if side(from, mid) < v {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    side(to, hi)
}

/// The curve of a motion that turned round: it is moving already, so there
/// is no soft start (that would look like a stop), only the landing.
fn land(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The last frame drawn, plain: what a motion starts from.
#[derive(Debug, Default)]
pub(super) struct Shown {
    /// The screen under any overlay.
    base: Buffer,
    /// The whole frame, while a thing that floats is open.
    full: Buffer,
    /// What was open, and where.
    opened: Vec<(Rect, Thing)>,
}

impl Shown {
    /// Keeps `buf`, the screen before its overlays are drawn.
    pub(super) fn keep_base(&mut self, theme: &Theme, buf: &Buffer, hits: &HitMap) {
        copy(&mut self.base, buf);
        for p in hits.images() {
            blank(&mut self.base, theme, p.rect);
        }
    }

    /// The last frame was under the smallest screen effects are drawn on.
    pub(super) fn small(&self) -> bool {
        let area = self.base.area;
        area.width < super::MIN_SIZE.0 || area.height < super::MIN_SIZE.1
    }

    /// Keeps the finished frame `buf`.
    pub(super) fn keep(&mut self, theme: &Theme, buf: &Buffer, hits: &HitMap) {
        self.opened.clear();
        self.opened.extend_from_slice(hits.opened());
        if self.opened.iter().any(|(_, t)| t.floats()) {
            copy(&mut self.full, buf);
            for p in hits.images() {
                blank(&mut self.full, theme, p.rect);
            }
        }
    }
}

/// Copies `from` into `to`, reusing its memory.
fn copy(to: &mut Buffer, from: &Buffer) {
    to.area = from.area;
    to.content.clone_from(&from.content);
}

/// Empties the cells of a picture: away from their place they are pieces of
/// it (kitty placeholders) or the ground of its pixels. They get the theme's
/// ground: the terminal's own may be another colour.
fn blank(buf: &mut Buffer, theme: &Theme, picture: Rect) {
    for at in picture.intersection(buf.area).positions() {
        buf[at] = empty(theme);
    }
}

fn empty(theme: &Theme) -> Cell {
    let mut cell = Cell::default();
    cell.set_fg(theme.text).set_bg(theme.bg);
    cell
}

/// A thing on its way.
#[derive(Debug)]
pub struct Moving {
    /// What moves.
    pub thing: Thing,
    /// It opens (else it closes).
    pub open: bool,
    /// How far it was open at the start.
    from: f32,
    /// It turned round on its way.
    turned: bool,
    start: Instant,
    /// The plain frame of the state it leaves.
    old: Buffer,
    /// Where it was, for one that closes (the new frame has none).
    rect: Option<Rect>,
}

impl Moving {
    /// `thing` starts to open or close at `now`, from the last frame
    /// `shown`; `turned` is its motion so far when it turns round.
    pub(super) fn new(
        thing: Thing,
        open: bool,
        shown: &Shown,
        turned: Option<&Moving>,
        now: Instant,
    ) -> Self {
        let old = if thing.floats() && !open {
            &shown.full
        } else {
            &shown.base
        };
        Self {
            thing,
            open,
            from: turned.map_or(if open { 0.0 } else { 1.0 }, |m| m.at(now)),
            turned: turned.is_some(),
            start: now,
            old: old.clone(),
            rect: shown
                .opened
                .iter()
                .find(|(_, t)| *t == thing)
                .map(|(r, _)| *r),
        }
    }

    fn goal(&self) -> f32 {
        f32::from(u8::from(self.open))
    }

    /// The time it has. A part of the way takes less, but more than its
    /// part of the time: a short way back is no snap.
    fn time(&self) -> Duration {
        let way = (self.goal() - self.from).abs().min(1.0);
        self.thing.duration().mul_f32(way.sqrt())
    }

    /// When it is over.
    pub fn end(&self) -> Instant {
        self.start + self.time()
    }

    /// How far it is open at `now`: one frame ahead of the clock, so the
    /// frame that answers the key already moves.
    pub(super) fn at(&self, now: Instant) -> f32 {
        if now >= self.end() {
            return self.goal();
        }
        let gone = now.saturating_duration_since(self.start) + FRAME;
        let t = gone.as_secs_f32() / (self.time() + FRAME).as_secs_f32();
        let eased = if self.turned { land(t) } else { ease(t) };
        self.from + (self.goal() - self.from) * eased
    }

    /// Row `y` of `rect`, which rolls down from its top edge, is in sight.
    pub(super) fn reached(&self, rect: Rect, y: u16, now: Instant) -> bool {
        let at = edge(self.at(now), rect.height.saturating_sub(1));
        y < rect.y.saturating_add(at) || now >= self.end()
    }

    /// Draws it over `buf`, the plain new frame with hit map `hits`, as of
    /// `now`.
    pub(super) fn draw(&self, theme: &Theme, now: Instant, hits: &HitMap, buf: &mut Buffer) {
        if now >= self.end() || self.old.area != buf.area {
            return;
        }
        let rect = if self.open {
            let mine = hits.opened().iter().find(|(_, t)| *t == self.thing);
            mine.map(|(r, _)| *r)
        } else {
            self.rect
        };
        let Some(rect) = rect.map(|r| r.intersection(buf.area)) else {
            return;
        };
        if rect.width < 2 || rect.height < 2 {
            return;
        }
        let kept: Vec<(Position, Cell)> = hits
            .images()
            .iter()
            .flat_map(|p| p.rect.intersection(buf.area).positions())
            .map(|at| (at, buf[at].clone()))
            .collect();
        let mut new = buf.clone();
        for p in hits.images() {
            blank(&mut new, theme, p.rect);
        }
        let (with, without) = if self.open {
            (&new, &self.old)
        } else {
            (&self.old, &new)
        };
        let scene = Scene {
            with,
            without,
            rect,
            open: self.at(now),
            // The screen under an open menu is dimmed at once.
            dimmed: self.open && self.thing.floats(),
            theme,
            text: rgb_of(theme.text).unwrap_or(C::WHITE),
            ground: rgb_of(theme.bg).unwrap_or(C::BLACK),
        };
        let region = match self.thing.way() {
            Way::Aside => scene.aside(buf),
            Way::Down => scene.roll(false, buf),
            Way::Up => scene.roll(true, buf),
        };
        halves(buf, theme, region);
        if theme.depth() == Depth::C256 {
            super::quantize(buf, region);
        }
        for (at, cell) in kept {
            buf[at] = cell;
        }
        tidy(buf, region);
    }
}

/// Where the moving edge of a thing `open` so far is, `far` cells from its
/// place when shut. Whole cells: the block characters that stand between two
/// (`▏`, `▔`) are thinner than the lines, and the edge flickers in kitty.
fn edge(open: f32, far: u16) -> u16 {
    let pos = open.clamp(0.0, 1.0) * f32::from(far);
    // In 0..=far by the clamp.
    (pos.round() as u16).min(far)
}

/// One frame of a motion: the two plain frames and how far it is.
struct Scene<'a> {
    /// The frame with the thing.
    with: &'a Buffer,
    /// The frame without it.
    without: &'a Buffer,
    /// The thing's place in `with`.
    rect: Rect,
    /// How far it is open.
    open: f32,
    /// `without` lies under a backdrop.
    dimmed: bool,
    theme: &'a Theme,
    text: C,
    ground: C,
}

impl Scene<'_> {
    fn fg(&self, c: &Cell) -> C {
        rgb_of(c.fg).unwrap_or(self.text)
    }

    fn bg(&self, c: &Cell) -> C {
        rgb_of(c.bg).unwrap_or(self.ground)
    }

    /// `c`, its text sunk into its ground by `k`.
    fn sunk(&self, c: &Cell, k: f32) -> Cell {
        let mut out = c.clone();
        if k > 0.0 {
            out.set_fg(rgb(self.fg(c).mix(self.bg(c), k)));
        }
        out
    }

    /// From `a` (0) to `b` (1): the ground blends; the text of `a` sinks
    /// into it in the first half and `b`'s rises in the second, so two
    /// texts are never mixed. `same`: both show one text, and it stays.
    fn cross(&self, a: &Cell, b: &Cell, k: f32, same: bool) -> Cell {
        if a == b {
            return b.clone();
        }
        let ground = self.bg(a).mix(self.bg(b), k);
        let (cell, fg) = if same {
            (b, self.fg(a).mix(self.fg(b), k))
        } else if k < 0.5 {
            (a, self.fg(a).mix(ground, k * 2.0))
        } else {
            (b, self.fg(b).mix(ground, (1.0 - k) * 2.0))
        };
        let mut out = cell.clone();
        out.set_bg(rgb(ground));
        out.set_fg(rgb(fg));
        out
    }

    /// The cell the thing uncovers.
    fn under(&self, x: u16, y: u16) -> Cell {
        let mut c = self.without[(x, y)].clone();
        if self.dimmed {
            let style = self.theme.backdrop(c.style());
            c.modifier = Modifier::empty();
            c.set_style(style);
        }
        c
    }

    /// Where the moving edge is ([`edge`]).
    fn edge(&self, far: u16) -> u16 {
        edge(self.open, far)
    }

    /// The thing comes in from the left. Its cells travel with its right
    /// edge and so does the view beside it, in both of its layouts: what
    /// they share stays readable all the way, the rest crosses over. The
    /// cells at the right end that are alike in both stand still.
    fn aside(&self, buf: &mut Buffer) -> Rect {
        let all = Rect {
            width: buf.area.right() - self.rect.x,
            ..self.rect
        };
        let far = self.rect.width - 1;
        let at = self.edge(far);
        let off = far - at;
        let blank = empty(self.theme);
        // The edge glows on its way.
        let glow = 0.6 * (1.0 - (2.0 * self.open - 1.0).powi(2));
        let accent = rgb_of(self.theme.accent).unwrap_or(self.text);
        for y in all.top()..all.bottom() {
            let mut still = all.right();
            while still > self.rect.right()
                && self.with[(still - 1, y)] == self.without[(still - 1, y)]
            {
                still -= 1;
            }
            for x in all.left()..all.right() {
                let i = x - all.x;
                buf[(x, y)] = if i < at {
                    self.sunk(&self.with[(x + off, y)], (1.0 - self.open) * 0.75)
                } else if i == at {
                    let mut c = self.with[(all.x + far, y)].clone();
                    if c.symbol() == SEPARATOR {
                        c.set_fg(rgb(self.fg(&c).mix(accent, glow)));
                    }
                    c
                } else if x >= still {
                    self.with[(x, y)].clone()
                } else {
                    let shut = |x: u16| self.without.cell((x - at, y)).unwrap_or(&blank);
                    let open = |x: u16| self.with.cell((x + off, y)).unwrap_or(&blank);
                    let alike = |x: u16| shut(x).symbol() == open(x).symbol();
                    // One letter in common is not one text.
                    let same = alike(x) && (alike(x + 1) || alike(x - 1));
                    self.cross(shut(x), open(x), self.open, same)
                };
            }
        }
        all
    }

    /// The thing rolls out of its top edge, or (`up`) out of its bottom
    /// one, over the screen. Its rows stand still, its far edge moves.
    fn roll(&self, up: bool, buf: &mut Buffer) -> Rect {
        let r = self.rect;
        let at = self.edge(r.height - 1);
        for i in 0..r.height {
            // `i` counts from the edge it hangs on.
            let row = |i: u16| if up { r.bottom() - 1 - i } else { r.y + i };
            let y = row(i);
            // The rows next to the moving edge are still coming up.
            let near = 1.0 - f32::from(at.saturating_sub(i)) / 4.0;
            let dim = near.max(0.0) * 0.7 * (1.0 - self.open * self.open);
            for x in r.left()..r.right() {
                buf[(x, y)] = if i < at {
                    self.sunk(&self.with[(x, y)], dim)
                } else if i == at {
                    self.with[(x, row(r.height - 1))].clone()
                } else {
                    self.under(x, y)
                };
            }
        }
        r
    }
}

fn rgb(c: C) -> Color {
    let (r, g, b) = c.bytes();
    Color::Rgb(r, g, b)
}

/// The second half of a wide character has no colours of its own (it is never
/// drawn). Where the first half was cut off, it gets the ground beside it.
fn halves(buf: &mut Buffer, theme: &Theme, region: Rect) {
    for y in region.top()..region.bottom() {
        for x in region.left()..region.right() {
            let c = &buf[(x, y)];
            if c.bg != Color::Reset || !matches!(c.symbol(), " " | "") {
                continue;
            }
            if x > 0 && buf[(x - 1, y)].symbol().width() == 2 {
                continue;
            }
            let beside = buf.cell((x + 1, y)).map(|c| c.bg);
            let bg = beside.filter(|c| *c != Color::Reset).unwrap_or(theme.bg);
            buf[(x, y)].set_bg(bg);
        }
    }
}

/// A wide character that a moved edge cut in half becomes a blank: a
/// terminal would draw it over the cell beside it.
fn tidy(buf: &mut Buffer, region: Rect) {
    for y in region.top()..region.bottom() {
        for x in region.left()..region.right() {
            let symbol = buf[(x, y)].symbol();
            if symbol.len() == 1 || symbol.width() < 2 {
                continue;
            }
            let whole = buf
                .cell((x + 1, y))
                .is_some_and(|c| matches!(c.symbol(), " " | ""));
            if !whole {
                buf[(x, y)].set_symbol(" ");
            }
        }
    }
}

#[cfg(test)]
#[path = "motion_tests.rs"]
mod tests;
