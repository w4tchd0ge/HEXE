//! Eye candy (`[ui] eyecandy`, off by default): short visual effects drawn
//! as a post-pass over the frame [`crate::ui::render`] has just drawn.
//!
//! The effects come from `tachyonfx` (decision log, "Eye candy"). They are
//! visual only: they change cell styles of the drawn buffer, never bytes,
//! symbols, state, the hit map or the semantic tree. Each one is short (at
//! most 400 ms) and ends with the buffer exactly as the plain render drew it:
//! an effect whose time is up is not applied at all.
//!
//! Time is the app's injectable clock ([`crate::app::AppState::now`]),
//! stamped once before each frame ([`EyeCandy::stamp`]); the post-pass
//! never reads a clock. An effect is rebuilt from its [`Kind`] and processed
//! for its whole elapsed time every frame, so a frame is a pure function of
//! the state and that stamp (and tests can step it).
//!
//! The event loop wakes for frames only while an effect lives
//! ([`EyeCandy::deadline`]); with eye candy off, or nothing alive, it runs
//! exactly as without this module.
//!
//! Degrade: truecolor gets the full effects; 256 colours too, with every
//! colour an effect wrote mapped to the nearest xterm-256 index; 16 colours
//! and no colour get a single-step highlight (bold for the first half of
//! the effect); `[ui] reduced_motion` or a reduced-motion variable
//! ([`REDUCED_MOTION_VARS`]) turns it all off; a screen under 60×16 gets
//! none.

pub(crate) mod app;

use std::time::{Duration, Instant};

use hexe_core::tree::NodeId;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use tachyonfx::{fx, Effect, Interpolation, Motion};

use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::{Depth, Theme};
use crate::ui::roles::Part;

/// The [`crate::ui::SCREEN_NOTE`] slot carrying the toast's rect (the
/// status line records it; the toast effects read it).
pub const TOAST_SLOT: usize = 40;

/// Time between two frames while an effect lives (30 fps).
pub const FRAME: Duration = Duration::from_millis(33);

/// The smallest screen effects are drawn on (the full layout's minimum).
pub const MIN_SIZE: (u16, u16) = (crate::ui::MIN_WIDTH, crate::ui::MIN_HEIGHT);

/// Least time between two new-row fades: a flood of proxied traffic fades
/// at most one row per gap (the newest), never one per request.
pub const ROW_GAP: Duration = Duration::from_millis(120);

/// Most effects alive at once; the oldest give way.
const MAX_LIVE: usize = 8;

/// Environment variables that ask for reduced motion: any of them set and
/// non-empty turns eye candy off (`docs/CONFIG.md`, `[ui] eyecandy`).
pub const REDUCED_MOTION_VARS: [&str; 3] = ["NO_MOTION", "HEXE_NO_MOTION", "REDUCED_MOTION"];

/// True when the environment asks for reduced motion
/// ([`REDUCED_MOTION_VARS`]). Read once at start-up.
pub fn reduced_motion_env() -> bool {
    REDUCED_MOTION_VARS
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
}

/// One effect the app knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A new Traffic row fades from the accent to its normal colours.
    NewRow,
    /// A new Oracle hit: a short pulse on its row and its lens badge.
    Signal,
    /// Intercept held a request: a gentle pulse on the Held badges.
    Held,
    /// A toast slides in from the right.
    ToastIn,
    /// A toast fades out before it expires.
    ToastOut,
    /// The newly focused pane's top row sweeps in.
    Focus,
    /// A lens or tool switch sweeps the new view in.
    LensSwitch,
    /// The newly selected row of a view's tab list fades in from the
    /// accent (F9: the Recast tab list).
    TabShift,
}

impl Kind {
    /// Every kind, in the order the GIFs and docs list them.
    #[cfg(test)]
    pub const ALL: [Kind; 8] = [
        Kind::NewRow,
        Kind::Signal,
        Kind::ToastIn,
        Kind::ToastOut,
        Kind::Focus,
        Kind::LensSwitch,
        Kind::Held,
        Kind::TabShift,
    ];

    /// How long the effect runs.
    pub const fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Kind::NewRow | Kind::Signal | Kind::Held => 400,
            Kind::ToastIn => 250,
            Kind::ToastOut => 300,
            Kind::Focus => 300,
            Kind::LensSwitch => 250,
            Kind::TabShift => 240,
        })
    }
}

/// Where an effect draws, resolved against each frame's hit map.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// The screen without its first row (the stats bar) and last row (the
    /// status line).
    Body,
    /// A tree node's rect in the frame's layout map.
    Node(NodeId),
    /// The rule or header row of the first of these nodes that has one
    /// (else the top row of the first drawn at least three rows high): the
    /// focused pane's.
    PaneTop(Vec<NodeId>),
    /// Every region whose (lowered) target is a button running `action`,
    /// on screen row `row` when given.
    Button {
        /// The button's action.
        action: Action,
        /// Only regions on this screen row.
        row: Option<u16>,
    },
    /// The toast in the status line ([`TOAST_SLOT`]).
    Toast,
}

/// An effect in flight.
#[derive(Debug, Clone, PartialEq)]
pub struct Live {
    /// What it looks like.
    pub kind: Kind,
    /// Where it draws.
    pub targets: Vec<Target>,
    /// When it starts (may be in the future: a toast's fade-out).
    pub start: Instant,
}

impl Live {
    /// When it is over.
    pub fn end(&self) -> Instant {
        self.start + self.kind.duration()
    }
}

/// What the app looked like at the last frame, to notice what is new.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    /// Proxy history count.
    pub history: u64,
    /// Requests intercept holds.
    pub held: usize,
    /// Unseen Oracle interactions.
    pub signals: u64,
    /// The toast shown: its expiry and text.
    pub toast: Option<(Instant, String)>,
    /// The active tab and its focused pane's title.
    pub focus: (crate::tools::tab::TabId, String),
    /// An overlay owns focus.
    pub overlay: bool,
    /// The active tab and the lens shown.
    pub lens: (crate::tools::tab::TabId, Option<crate::shell::lens::Lens>),
    /// The selected row of the active view's tab list, when it has one.
    pub row: Option<NodeId>,
}

/// The eye-candy state: the setting, the clock stamp and the live effects.
#[derive(Debug, Default)]
pub struct EyeCandy {
    /// `[ui] eyecandy`.
    on: bool,
    /// `[ui] reduced_motion`.
    reduced: bool,
    /// A reduced-motion variable is set ([`reduced_motion_env`]).
    env_reduced: bool,
    /// The time of the frame being drawn ([`Self::stamp`]).
    now: Option<Instant>,
    /// Effects in flight, oldest first.
    live: Vec<Live>,
    /// The app at the last frame; `None` until the first look.
    pub(crate) watch: Option<Watch>,
    /// When the last new-row fade started (coalescing).
    pub(crate) last_row: Option<Instant>,
    /// The newest Traffic row id faded so far.
    pub(crate) newest_row: Option<u64>,
    /// The newest Oracle interaction pulsed so far.
    pub(crate) newest_signal: Option<u64>,
}

impl EyeCandy {
    /// Applies `[ui] eyecandy` and `[ui] reduced_motion`. Turning it off
    /// drops every live effect at once.
    pub fn configure(&mut self, on: bool, reduced: bool) {
        self.on = on;
        self.reduced = reduced;
        self.settle();
    }

    /// Records whether the environment asks for reduced motion.
    pub fn set_env_reduced(&mut self, reduced: bool) {
        self.env_reduced = reduced;
        self.settle();
    }

    /// `[ui] eyecandy` as configured (the Settings row and the toggle).
    pub fn configured(&self) -> bool {
        self.on
    }

    /// Effects are drawn: on, and nothing asks for reduced motion.
    pub fn effective(&self) -> bool {
        self.on && !self.reduced && !self.env_reduced
    }

    /// Off: forget the effects and what the app looked like.
    fn settle(&mut self) {
        if !self.effective() {
            self.live.clear();
            self.watch = None;
        }
    }

    /// Stamps the time of the frame about to be drawn.
    pub fn stamp(&mut self, now: Instant) {
        self.now = Some(now);
    }

    /// Effects in flight (tests, the recorder).
    #[cfg(test)]
    pub fn live(&self) -> &[Live] {
        &self.live
    }

    /// Starts `kind` at `start` over `targets`.
    pub fn start(&mut self, kind: Kind, targets: Vec<Target>, start: Instant) {
        if !self.effective() || targets.is_empty() {
            return;
        }
        // One of a kind on the same targets: the new one replaces it.
        self.live
            .retain(|l| !(l.kind == kind && l.targets == targets));
        if self.live.len() >= MAX_LIVE {
            self.live.remove(0);
        }
        self.live.push(Live {
            kind,
            targets,
            start,
        });
    }

    /// Drops the effects of `kinds`.
    pub fn cancel(&mut self, kinds: &[Kind]) {
        self.live.retain(|l| !kinds.contains(&l.kind));
    }

    /// Drops the effects that are over at `now`; true when one was (its
    /// last frame must be drawn plain).
    pub fn prune(&mut self, now: Instant) -> bool {
        let before = self.live.len();
        self.live.retain(|l| l.end() > now);
        self.live.len() != before
    }

    /// True when an effect is running at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.effective() && self.live.iter().any(|l| l.start <= now && now < l.end())
    }

    /// When the loop must wake for the next frame: a frame after the last
    /// one while an effect runs, else when the next one starts. `None` with
    /// nothing alive (or eye candy off): the loop is as without it.
    pub fn deadline(&self) -> Option<Instant> {
        if !self.effective() || self.live.is_empty() {
            return None;
        }
        let now = self.now?;
        if self.running(now) {
            return Some(now + FRAME);
        }
        // Pending (a toast's fade-out), or one ended since the last frame:
        // its start, or at once to draw the plain frame.
        self.live
            .iter()
            .map(|l| if l.start > now { l.start } else { now })
            .min()
    }

    /// The loop's timer fired at `now`: true when a frame is due (an
    /// effect runs, or one just ended and the plain frame must be drawn).
    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.effective() {
            return false;
        }
        let ended = self.prune(now);
        ended || self.running(now)
    }

    /// The post-pass: draws the live effects over `buf`, which
    /// [`crate::ui::render`] has just drawn (with `hits` its hit map).
    pub fn post_pass(&self, theme: &Theme, hits: &HitMap, buf: &mut Buffer) {
        if !self.effective() || self.live.is_empty() {
            return;
        }
        let pictures: Vec<Rect> = hits.images().iter().map(|p| p.rect).collect();
        self.draw_keeping(theme, hits, &pictures, buf);
    }

    /// [`Self::post_pass`], leaving the cells in `keep` (pictures: kitty
    /// placeholders, sixel areas) as drawn.
    fn draw_keeping(&self, theme: &Theme, hits: &HitMap, keep: &[Rect], buf: &mut Buffer) {
        if !self.effective() || self.live.is_empty() {
            return;
        }
        let Some(now) = self.now else {
            return;
        };
        let area = buf.area;
        if area.width < MIN_SIZE.0 || area.height < MIN_SIZE.1 {
            return;
        }
        let kept: Vec<(Rect, Vec<Cell>)> = keep
            .iter()
            .map(|r| r.intersection(area))
            .filter(|r| !r.is_empty())
            .map(|r| (r, r.positions().map(|p| buf[p].clone()).collect()))
            .collect();
        for live in &self.live {
            let Some(elapsed) = now.checked_duration_since(live.start) else {
                continue;
            };
            if elapsed >= live.kind.duration() {
                continue;
            }
            for target in &live.targets {
                for rect in resolve(target, hits, area) {
                    let rect = rect.intersection(area);
                    if !rect.is_empty() {
                        draw(live.kind, theme, elapsed, buf, rect);
                    }
                }
            }
        }
        for (rect, cells) in kept {
            for (p, cell) in rect.positions().zip(cells) {
                buf[p] = cell;
            }
        }
    }
}

/// The rects `target` covers in a frame of `area` with hit map `hits`.
fn resolve(target: &Target, hits: &HitMap, area: Rect) -> Vec<Rect> {
    match target {
        Target::Body => vec![Rect {
            y: area.y.saturating_add(1),
            height: area.height.saturating_sub(2),
            ..area
        }],
        Target::Node(id) => hits
            .layout()
            .iter()
            .filter(|(_, n, _)| n == id)
            .map(|(r, _, _)| *r)
            .take(1)
            .collect(),
        Target::PaneTop(ids) => ids
            .iter()
            .find_map(|id| {
                let mine = || hits.layout().iter().filter(move |(_, n, _)| n == id);
                // Its rule or header row, else the top row of its body.
                mine()
                    .find(|(_, _, p)| *p == Part::Header)
                    .or_else(|| mine().find(|(r, _, p)| *p == Part::Body && r.height >= 3))
                    .map(|(r, _, _)| Rect { height: 1, ..*r })
            })
            .into_iter()
            .collect(),
        Target::Button { action, row } => hits
            .lowered()
            .filter(|(r, t)| {
                matches!(t, HitTarget::Button(a) if **a == *action) && row.is_none_or(|y| r.y == y)
            })
            .map(|(r, _)| r)
            .collect(),
        Target::Toast => hits
            .notes_for(crate::ui::SCREEN_NOTE)
            .filter_map(|(slot, n)| match n {
                LayoutNote::Area(r) if slot == TOAST_SLOT => Some(r),
                _ => None,
            })
            .take(1)
            .collect(),
    }
}

/// Draws `kind` `elapsed` into its run over `rect`, as the theme's depth
/// allows.
fn draw(kind: Kind, theme: &Theme, elapsed: Duration, buf: &mut Buffer, rect: Rect) {
    match theme.depth() {
        Depth::TrueColor => run(kind, theme, elapsed, buf, rect),
        Depth::C256 => {
            run(kind, theme, elapsed, buf, rect);
            quantize(buf, rect);
        }
        // A single step: bold for the first half, then the plain frame.
        Depth::C16 | Depth::None => {
            if elapsed < kind.duration() / 2 {
                for p in rect.positions() {
                    buf[p].set_style(Style::default().add_modifier(Modifier::BOLD));
                }
            }
        }
    }
}

/// Builds `kind`'s effect and processes it for `elapsed` over `rect`.
fn run(kind: Kind, theme: &Theme, elapsed: Duration, buf: &mut Buffer, rect: Rect) {
    let ms = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);
    let mut effect = effect(kind, theme).with_area(rect);
    effect.process(tachyonfx::Duration::from_millis(ms), buf, rect);
}

/// `kind` as a tachyonfx effect, coloured from `theme`.
pub fn effect(kind: Kind, theme: &Theme) -> Effect {
    let ms = |k: Kind| u32::try_from(k.duration().as_millis()).unwrap_or(u32::MAX);
    let tint = mix(theme.accent, theme.bg, 0.35);
    match kind {
        Kind::NewRow | Kind::TabShift => {
            fx::fade_from(theme.accent, tint, (ms(kind), Interpolation::QuadOut))
        }
        Kind::Signal | Kind::Held => fx::ping_pong(fx::fade_to(
            theme.accent,
            tint,
            (ms(kind) / 2, Interpolation::SineInOut),
        )),
        Kind::ToastIn => fx::sweep_in(
            Motion::RightToLeft,
            10,
            0,
            theme.surface,
            (ms(kind), Interpolation::QuadOut),
        ),
        Kind::ToastOut => fx::fade_to_fg(theme.surface, (ms(kind), Interpolation::QuadIn)),
        Kind::Focus => fx::sweep_in(
            Motion::LeftToRight,
            16,
            0,
            theme.bg,
            (ms(kind), Interpolation::QuadOut),
        ),
        Kind::LensSwitch => fx::sweep_in(
            Motion::LeftToRight,
            24,
            0,
            theme.bg,
            (ms(kind), Interpolation::QuadOut),
        ),
    }
}

/// `a` mixed into `b` by `t` (0: `b`, 1: `a`), when both are RGB; else `a`.
fn mix(a: Color, b: Color, t: f32) -> Color {
    match (a, b) {
        (Color::Rgb(ar, ag, ab), Color::Rgb(br, bg, bb)) => {
            let m = |x: u8, y: u8| {
                let v = f32::from(x) * t + f32::from(y) * (1.0 - t);
                // In 0..=255 by construction (t in 0..=1).
                v.round().clamp(0.0, 255.0) as u8
            };
            Color::Rgb(m(ar, br), m(ag, bg), m(ab, bb))
        }
        _ => a,
    }
}

/// Maps every RGB colour in `rect` to its nearest xterm-256 index (256
/// colours: an effect's in-between colours are RGB).
fn quantize(buf: &mut Buffer, rect: Rect) {
    let q = |c: Color| match c {
        Color::Rgb(r, g, b) => Color::Indexed(crate::theme::color::nearest_256(
            crate::theme::color::Rgb(r, g, b),
        )),
        other => other,
    };
    for p in rect.positions() {
        let cell = &mut buf[p];
        cell.fg = q(cell.fg);
        cell.bg = q(cell.bg);
    }
}

#[cfg(test)]
mod scenes;
#[cfg(test)]
mod tests;
