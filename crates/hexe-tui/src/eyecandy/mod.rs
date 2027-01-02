//! Eye candy (`[ui] eyecandy`, on by default): short visual effects drawn
//! as a post-pass over the frame [`crate::ui::render`] has just drawn.
//!
//! The effects come from `tachyonfx` (decision log, "Eye candy"). They are
//! visual only: they change the drawn buffer, never bytes, state, the hit
//! map or the semantic tree. They change cell styles; only [`motion`]
//! (things that open and close) moves symbols too. Each one is short (at
//! most 400 ms) and ends with the buffer exactly as the plain render drew it:
//! an effect whose time is up is not applied at all.
//!
//! Time is the app's injectable clock ([`crate::app::AppState::now`]),
//! stamped once before each frame ([`EyeCandy::stamp`]); the post-pass
//! never reads a clock. An effect is rebuilt from its [`Kind`] and processed
//! for its whole elapsed time every frame, so a frame is a pure function of
//! the state and that stamp (and tests can step it).
//!
//! The event loop wakes for frames (30 a second; 60 during a [`motion`],
//! unless the terminal is slow) only while an effect lives
//! ([`EyeCandy::deadline`]); with eye candy off, or nothing alive, it runs
//! exactly as without this module.
//!
//! Degrade: truecolor gets the full effects; 256 colours too, with every
//! colour an effect wrote mapped to the nearest xterm-256 index; 16 colours
//! and no colour get a single-step highlight (bold for the first half of
//! the effect) and no [`motion`]; `[ui] reduced_motion` or a reduced-motion variable
//! ([`REDUCED_MOTION_VARS`]) turns it all off; a screen under 60×16 gets
//! none.

pub(crate) mod app;
pub mod motion;

use std::time::{Duration, Instant};

use hexe_core::tree::NodeId;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use tachyonfx::{fx, Effect, Interpolation, Motion};

use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::top_panel;
use crate::theme::{Depth, Theme};
use crate::ui::roles::Part;

/// The [`crate::ui::SCREEN_NOTE`] slot carrying the toast's rect (the
/// status line records it; the toast effects read it).
pub const TOAST_SLOT: usize = 40;

/// Time between two frames while an effect lives (30 fps).
pub const FRAME: Duration = Duration::from_millis(33);

/// A frame that takes longer than this to draw and write is too slow for the
/// 60 frames a second of a [`motion`]: two in a row and motions run at
/// [`FRAME`] for [`SLOW_REST`].
pub const FAST_FRAME: Duration = Duration::from_millis(12);

/// The smallest screen effects are drawn on (the full layout's minimum).
pub const MIN_SIZE: (u16, u16) = (crate::ui::MIN_WIDTH, crate::ui::MIN_HEIGHT);

/// Least time between two glints: a scan that finds many things in a row
/// lights the bar now and then, never all the time. A finding inside the
/// gap gets none (its count and notification say it).
pub const GLINT_GAP: Duration = Duration::from_secs(2);

/// Least time between two new-row fades: a flood of proxied traffic fades
/// at most one row per gap (the newest), never one per request.
pub const ROW_GAP: Duration = Duration::from_millis(120);

/// Most effects alive at once; the oldest give way.
const MAX_LIVE: usize = 8;
/// New rows that fade in a row before arriving traffic counts as a
/// flood: from then on no row fades until traffic pauses for
/// [`FLOOD_QUIET`], so a flood costs what it costs with eye candy off.
pub const FLOOD_ROWS: u8 = 4;
/// The pause in arriving rows that ends a flood.
pub const FLOOD_QUIET: Duration = Duration::from_millis(1000);
/// A frame with an effect in it that takes longer than this to draw and
/// write is slow (a thin line, a slow terminal).
pub const SLOW_FRAME: Duration = Duration::from_millis(45);
/// Slow frames in a row before the effects rest.
const SLOW_FRAMES: u8 = 2;
/// How long the effects rest on a slow terminal: input goes first.
pub const SLOW_REST: Duration = Duration::from_secs(20);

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

#[cfg(test)]
thread_local! {
    /// This test asked for the effects ([`with_config_effects`]).
    static CONFIG_EFFECTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True when `[ui] eyecandy` may turn the effects on. Always in the app.
/// In tests and captures only when the test asks for it
/// ([`with_config_effects`]): `eyecandy` is on by default, and a frame
/// drawn in the middle of a fade is not what a snapshot should hold.
/// (A test that sets [`EyeCandy::configure`] itself is not affected.)
pub fn from_config() -> bool {
    #[cfg(test)]
    {
        CONFIG_EFFECTS.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        true
    }
}

/// Runs `f` with `[ui] eyecandy` taking effect in this test's thread.
#[cfg(test)]
pub fn with_config_effects<T>(f: impl FnOnce() -> T) -> T {
    CONFIG_EFFECTS.with(|c| c.set(true));
    let out = f();
    CONFIG_EFFECTS.with(|c| c.set(false));
    out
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
    /// A new finding: one light runs along the top bar's lower edge to its
    /// findings entry (F15).
    Glint,
    /// A tag added to one request: stamped on, left to right (TAGS).
    TagStamp,
    /// Its entry in the left panel's Tags group pulses once.
    TagEntry,
    /// What a picked tag found, or several requests tagged at once: they
    /// glow together and settle.
    TagFound,
}

impl Kind {
    /// Every kind, in the order the GIFs and docs list them.
    #[cfg(test)]
    pub const ALL: [Kind; 12] = [
        Kind::NewRow,
        Kind::Signal,
        Kind::ToastIn,
        Kind::ToastOut,
        Kind::Focus,
        Kind::LensSwitch,
        Kind::Held,
        Kind::TabShift,
        Kind::Glint,
        Kind::TagStamp,
        Kind::TagEntry,
        Kind::TagFound,
    ];

    /// How long the effect runs.
    pub const fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Kind::NewRow | Kind::Signal | Kind::Held | Kind::Glint => 400,
            Kind::ToastIn => 250,
            Kind::ToastOut => 300,
            Kind::Focus => 300,
            Kind::TagStamp | Kind::TagEntry | Kind::TagFound => 300,
            Kind::LensSwitch => 250,
            Kind::TabShift => 240,
        })
    }
}

/// Where an effect draws, resolved against each frame's hit map.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// The screen without the top bar's panel and its last row (the status
    /// line).
    Body,
    /// A tree node's rect in the frame's layout map.
    Node(NodeId),
    /// The tags a list row shows ([`HitMap::tagged`]).
    Tags(NodeId),
    /// The rule or header row of the first of these nodes that has one
    /// (else the top row of the first drawn at least three rows high): the
    /// focused pane's.
    PaneTop(Vec<NodeId>),
    /// Every region whose (lowered) target is a button running `action`,
    /// only those on the top bar when `bar` is set.
    Button {
        /// The button's action.
        action: Action,
        /// Only the top bar's entries.
        bar: bool,
    },
    /// The top bar's lower edge from the screen's side farther from the
    /// bar entry `0` to that entry's far end. Nothing when the entry is not
    /// drawn (hidden by `[ui.bars]`).
    BarEdge(NodeId),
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
    /// The newest scanner finding's `seq`, and how many findings of this
    /// session the user has not looked at.
    pub findings: (u64, usize),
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
    /// A tip stands above the status line.
    pub tip: bool,
    /// The open entry window asks a question.
    pub asks: bool,
    /// Tags picked in the left panel whose rows the list shows.
    pub tag_found: u32,
    /// What is open of the things that open with a motion.
    pub open: Vec<motion::Thing>,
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
    /// When the last glint started ([`GLINT_GAP`]).
    pub(crate) last_glint: Option<Instant>,
    /// The newest Traffic row id faded so far.
    pub(crate) newest_row: Option<u64>,
    /// The newest Oracle interaction pulsed so far.
    pub(crate) newest_signal: Option<u64>,
    /// The requests just tagged, with the tag and since when: its effect
    /// starts when their rows show it.
    pub(crate) tagged: Option<(Vec<hexe_core::history::HistoryId>, String, Instant)>,
    /// The left panel's entry still to pulse, and since when.
    pub(crate) tag_entry: Option<(hexe_core::tree::NodeKey, Instant)>,
    /// The startup screen fading out over the first frames.
    outro: Option<outro::Outro>,
    /// When the last new Traffic row was seen, and how many faded in a
    /// row ([`FLOOD_ROWS`]).
    pub(crate) last_arrival: Option<Instant>,
    pub(crate) row_streak: u8,
    /// Slow frames in a row, and until when the effects rest for them.
    slow: u8,
    rest_until: Option<Instant>,
    /// Frames over [`FAST_FRAME`] in a row, and until when motions run at
    /// 30 fps for them.
    late: u8,
    steady_until: Option<Instant>,
    /// Things opening or closing, the panel first.
    moving: Vec<motion::Moving>,
    /// The last plain frame, which a motion starts from. Rendering keeps it
    /// (it has the frame, and only a shared reference to the state).
    shown: std::cell::RefCell<motion::Shown>,
    /// Things whose next change is shown at once ([`Self::hold`]).
    held: Vec<motion::Thing>,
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

    /// Turns the effects on or off, keeping what holds them off ("Your
    /// setup" previews its box with it).
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        self.settle();
    }

    /// `[ui] reduced_motion` is set.
    pub fn reduced(&self) -> bool {
        self.reduced
    }

    /// The reduced-motion variable that is set, if one holds the effects
    /// off ([`REDUCED_MOTION_VARS`]).
    pub fn env_reduced_by(&self) -> Option<&'static str> {
        if !self.env_reduced {
            return None;
        }
        REDUCED_MOTION_VARS
            .iter()
            .copied()
            .find(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
            .or(Some("NO_MOTION"))
    }

    /// `[ui] eyecandy` as configured (the Settings row and the toggle).
    pub fn configured(&self) -> bool {
        self.on
    }

    /// Effects are drawn: on, and nothing asks for reduced motion.
    pub fn effective(&self) -> bool {
        self.on && !self.reduced && !self.env_reduced
    }

    /// The startup screen's last frame, to fade out of over the first
    /// frames (not with reduced motion; whatever `[ui] eyecandy` says).
    pub fn set_outro(&mut self, from: Buffer) {
        if !self.reduced && !self.env_reduced {
            self.outro = Some(outro::Outro::new(from));
        }
    }

    /// True while the startup screen fades out.
    #[cfg(test)]
    pub fn leaving(&self) -> bool {
        self.outro.is_some()
    }

    /// Off: forget the effects and what the app looked like.
    fn settle(&mut self) {
        if self.reduced || self.env_reduced {
            self.outro = None;
        }
        if !self.effective() {
            self.live.clear();
            self.tagged = None;
            self.tag_entry = None;
            self.moving.clear();
            self.shown.take();
            self.watch = None;
        }
    }

    /// Stamps the time of the frame about to be drawn.
    pub fn stamp(&mut self, now: Instant) {
        self.now = Some(now);
        if let Some(o) = &mut self.outro {
            o.start.get_or_insert(now);
            if o.over(now) {
                self.outro = None;
            }
        }
    }

    /// Effects in flight (tests, the recorder).
    #[cfg(test)]
    pub fn live(&self) -> &[Live] {
        &self.live
    }

    /// Starts `kind` at `start` over `targets`.
    pub fn start(&mut self, kind: Kind, targets: Vec<Target>, start: Instant) {
        if !self.effective() || targets.is_empty() || self.resting(start) {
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

    /// True while the effects rest because the terminal is slow.
    pub fn resting(&self, now: Instant) -> bool {
        self.rest_until.is_some_and(|until| now < until)
    }

    /// A frame was drawn and written in `cost`, at `now`. Two slow ones
    /// in a row with an effect in them: the effects (and the startup
    /// screen's fade) are dropped and rest for [`SLOW_REST`], so drawing
    /// never holds input up on a slow terminal.
    pub fn drew(&mut self, cost: Duration, now: Instant) {
        let busy = self.outro.is_some() || self.running(now);
        if !self.moving.is_empty() {
            self.late = if cost < FAST_FRAME { 0 } else { self.late + 1 };
            if self.late >= SLOW_FRAMES {
                self.late = 0;
                self.steady_until = Some(now + SLOW_REST);
            }
        }
        if !busy || cost < SLOW_FRAME {
            self.slow = 0;
            return;
        }
        self.slow = self.slow.saturating_add(1);
        if self.slow >= SLOW_FRAMES {
            self.slow = 0;
            self.live.clear();
            self.moving.clear();
            self.outro = None;
            self.rest_until = Some(now + SLOW_REST);
        }
    }

    /// A new Traffic row arrived at `now`: true when it may fade. In a
    /// flood (more than [`FLOOD_ROWS`] without a pause of
    /// [`FLOOD_QUIET`]) none does.
    pub fn row_may_fade(&mut self, now: Instant) -> bool {
        let quiet = self
            .last_arrival
            .is_none_or(|t| now.saturating_duration_since(t) >= FLOOD_QUIET);
        if quiet {
            self.row_streak = 0;
        }
        self.last_arrival = Some(now);
        self.row_streak = self.row_streak.saturating_add(1);
        self.row_streak <= FLOOD_ROWS
    }

    /// Drops the effects of `kinds`.
    pub fn cancel(&mut self, kinds: &[Kind]) {
        self.live.retain(|l| !kinds.contains(&l.kind));
    }

    /// Drops the effects that are over at `now`; true when one was (its
    /// last frame must be drawn plain).
    pub fn prune(&mut self, now: Instant) -> bool {
        let before = self.live.len() + self.moving.len();
        self.live.retain(|l| l.end() > now);
        self.moving.retain(|m| m.end() > now);
        self.live.len() + self.moving.len() != before
    }

    /// True when an effect is running at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.effective()
            && (self.live.iter().any(|l| l.start <= now && now < l.end())
                || self.moving.iter().any(|m| now < m.end()))
    }

    /// When the loop must wake for the next frame: a frame after the last
    /// one while an effect runs, else when the next one starts. `None` with
    /// nothing alive (or eye candy off): the loop is as without it.
    pub fn deadline(&self) -> Option<Instant> {
        if self.outro.is_some() {
            return self.now.map(|now| now + FRAME);
        }
        if !self.effective() || (self.live.is_empty() && self.moving.is_empty()) {
            return None;
        }
        let now = self.now?;
        if self.running(now) {
            let steady = self.steady_until.is_some_and(|until| now < until);
            let fast = !self.moving.is_empty() && !steady;
            return Some(now + if fast { motion::FRAME } else { FRAME });
        }
        // Pending (a toast's fade-out), or one ended since the last frame:
        // its start, or at once to draw the plain frame.
        self.live
            .iter()
            .map(|l| if l.start > now { l.start } else { now })
            .chain(self.moving.iter().map(|_| now))
            .min()
    }

    /// The loop's timer fired at `now`: true when a frame is due (an
    /// effect runs, or one just ended and the plain frame must be drawn).
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.outro.is_some() {
            return true;
        }
        if !self.effective() {
            return false;
        }
        let ended = self.prune(now);
        ended || self.running(now)
    }

    /// The post-pass: draws the live effects over `buf`, which
    /// [`crate::ui::render`] has just drawn (with `hits` its hit map).
    pub fn post_pass(&self, theme: &Theme, hits: &HitMap, buf: &mut Buffer) {
        if let (Some(o), Some(now)) = (&self.outro, self.now) {
            let pictures: Vec<Rect> = hits.images().iter().map(|p| p.rect).collect();
            o.draw(theme, now, &pictures, buf);
        }
        if !self.effective() {
            return;
        }
        if motion_depth(theme) {
            self.shown.borrow_mut().keep(theme, buf, hits);
        }
        if !self.live.is_empty() {
            let pictures: Vec<Rect> = hits.images().iter().map(|p| p.rect).collect();
            self.draw_keeping(theme, hits, &pictures, buf);
        }
        if let Some(now) = self.now {
            for m in &self.moving {
                m.draw(theme, now, hits, buf);
            }
        }
    }

    /// Keeps the screen in `buf` before its overlays are drawn: a motion
    /// that starts with the next frame starts from it.
    pub fn keep_base(&self, theme: &Theme, hits: &HitMap, buf: &Buffer) {
        if self.effective() && motion_depth(theme) {
            self.shown.borrow_mut().keep_base(theme, buf, hits);
        }
    }

    /// Moves `thing` open or shut from `now` on, from where it is when it is
    /// already on its way.
    pub(crate) fn go(&mut self, thing: motion::Thing, open: bool, theme: &Theme, now: Instant) {
        let turned = self
            .moving
            .iter()
            .position(|m| m.thing == thing)
            .map(|i| self.moving.remove(i));
        let rests = !self.effective() || self.resting(now) || !motion_depth(theme);
        let shown = self.shown.get_mut();
        if rests || shown.small() {
            return;
        }
        let new = motion::Moving::new(thing, open, shown, turned.as_ref(), now);
        self.moving.push(new);
        // The screen moves under what floats over it.
        self.moving.sort_by_key(|m| m.thing.floats());
    }

    /// `thing` is where it is now, and its next change is shown at once (the
    /// panel's edge follows the pointer).
    pub fn hold(&mut self, thing: motion::Thing) {
        self.still(thing);
        self.held.push(thing);
    }

    /// Ends the motion of `thing`: the next frame shows it in place.
    pub(crate) fn still(&mut self, thing: motion::Thing) {
        self.moving.retain(|m| m.thing != thing);
    }

    /// The things [`Self::hold`] held since the last frame.
    pub(crate) fn take_held(&mut self) -> Vec<motion::Thing> {
        std::mem::take(&mut self.held)
    }

    /// The entry window drawn in this frame shows its row `y`: the terminal's
    /// caret is drawn by the terminal, over a window still on its way.
    pub fn entry_reached(&self, hits: &HitMap, y: u16) -> bool {
        let entry = motion::Thing::Entry;
        let rect = hits.opened().iter().find(|(_, t)| *t == entry);
        let moving = self.moving.iter().find(|m| m.thing == entry && m.open);
        match (rect, moving, self.now) {
            (Some((rect, _)), Some(m), Some(now)) => m.reached(*rect, y, now),
            _ => true,
        }
    }

    /// Things on their way.
    #[cfg(test)]
    pub fn moving(&self) -> &[motion::Moving] {
        &self.moving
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

/// True when `theme` has the colours a motion needs: with 16 or none a thing
/// opens and closes at once.
fn motion_depth(theme: &Theme) -> bool {
    matches!(theme.depth(), Depth::TrueColor | Depth::C256)
}

/// The rects `target` covers in a frame of `area` with hit map `hits`.
fn resolve(target: &Target, hits: &HitMap, area: Rect) -> Vec<Rect> {
    match target {
        Target::Body => {
            let bar = top_panel::of(hits).map_or(1, |p| p.height);
            vec![Rect {
                y: area.y.saturating_add(bar),
                height: area.height.saturating_sub(bar.saturating_add(1)),
                ..area
            }]
        }
        Target::Node(id) => hits
            .layout()
            .iter()
            .filter(|(_, n, _)| n == id)
            .map(|(r, _, _)| *r)
            .take(1)
            .collect(),
        Target::Tags(id) => hits
            .tagged()
            .iter()
            .filter(|(_, n)| n == id)
            .map(|(r, _)| *r)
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
        Target::Button { action, bar } => {
            let panel = top_panel::of(hits).unwrap_or(Rect { height: 1, ..area });
            hits.lowered()
                .filter(|(_, t)| matches!(t, HitTarget::Button(a) if **a == *action))
                .map(|(r, _)| r)
                .filter(|r| !*bar || r.intersects(panel))
                // A bar entry's own cells, not the air it answers on.
                .map(|r| {
                    if r.intersects(panel) {
                        r.intersection(top_panel::entry_row(panel))
                    } else {
                        r
                    }
                })
                .collect()
        }
        Target::BarEdge(id) => {
            let Some(panel) = top_panel::of(hits) else {
                return Vec::new();
            };
            let entry = hits.layout().iter().find(|(_, n, _)| n == id);
            entry
                .map(|(r, _, _)| r.intersection(panel))
                .filter(|r| !r.is_empty())
                .map(|r| {
                    let edge = top_panel::edge_row(panel);
                    let from_left = r.left() - panel.left() >= panel.right() - r.right();
                    let (x, right) = if from_left {
                        (panel.left(), r.right())
                    } else {
                        (r.left(), panel.right())
                    };
                    Rect {
                        x,
                        width: right - x,
                        ..edge
                    }
                })
                .into_iter()
                .collect()
        }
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
            // The glint does not run here: only where it would come to rest.
            let rect = if kind == Kind::Glint {
                glint_rest(rect, buf.area)
            } else {
                rect
            };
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
    let from_right = rect.x > buf.area.x;
    let mut effect = match kind {
        Kind::Glint => glint(theme, from_right),
        _ => effect(kind, theme),
    }
    .with_area(rect);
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
        Kind::Glint => glint(theme, false),
        Kind::TagStamp => stamp(theme),
        Kind::TagEntry => pulse(theme),
        Kind::TagFound => glow(theme),
    }
}

/// The part of its time a stamp takes to run over the text, on the curve of
/// the panels and menus ([`motion::ease`]), whose landing is long.
const STAMP_RUN: f32 = 0.7;
/// The part of its time a stamped cell takes to cool down.
const STAMP_COOL: f32 = 0.55;

/// A stamp: the text comes up left to right, each cell lit as it lands, then
/// it settles.
fn stamp(theme: &Theme) -> Effect {
    let (accent, bright) = (theme.accent, theme.text);
    let timer = u32::try_from(Kind::TagStamp.duration().as_millis()).unwrap_or(u32::MAX);
    fx::effect_fn((), timer, move |(), cx, cells| {
        let at = cx.alpha();
        let area = cx.area;
        for (pos, cell) in cells {
            let along = f32::from(pos.x.saturating_sub(area.x)) / f32::from(area.width.max(1));
            let lands = motion::ease_reaches(along) * STAMP_RUN;
            if at < lands {
                // Not there yet.
                let ground = cell.bg;
                cell.set_fg(ground);
                continue;
            }
            let light = (1.0 - (at - lands) / STAMP_COOL.min(1.0 - lands)).clamp(0.0, 1.0);
            // The exchange's word is in the accent already: it goes bright.
            let lit = if cell.fg == accent { bright } else { accent };
            let fg = tinted(lit, cell.fg, light);
            cell.set_fg(fg);
            let bg = tinted(accent, cell.bg, light * 0.4);
            cell.set_bg(bg);
        }
    })
}

/// A pulse to the accent and back. Mixed as RGB: a fade through the hues
/// passes red, which reads as an error on a row of plain text.
fn pulse(theme: &Theme) -> Effect {
    let accent = theme.accent;
    let timer = u32::try_from(Kind::TagEntry.duration().as_millis()).unwrap_or(u32::MAX);
    fx::effect_fn((), timer, move |(), cx, cells| {
        let light = (cx.alpha() * std::f32::consts::PI).sin();
        for (_, cell) in cells {
            let (fg, bg) = (cell.fg, cell.bg);
            cell.set_fg(tinted(accent, fg, light));
            cell.set_bg(tinted(accent, bg, light * 0.35));
        }
    })
}

/// A glow: the ground takes some of the accent and lets it go; the text
/// stays as it is, readable all the way.
fn glow(theme: &Theme) -> Effect {
    let accent = theme.accent;
    let timer = u32::try_from(Kind::TagFound.duration().as_millis()).unwrap_or(u32::MAX);
    fx::effect_fn((), timer, move |(), cx, cells| {
        let left = 1.0 - cx.alpha();
        for (_, cell) in cells {
            let bg = tinted(accent, cell.bg, left * left * 0.3);
            cell.set_bg(bg);
        }
    })
}

/// `t` of `a` in `b`; `b` itself where it is no colour to mix (the
/// terminal's own).
fn tinted(a: Color, b: Color, t: f32) -> Color {
    match b {
        Color::Rgb(..) | Color::Indexed(_) if t > 0.0 => mix_rgb(a, b, t),
        _ => b,
    }
}

/// Cells of the glint's tail.
const GLINT_TAIL: f32 = 22.0;
/// Cells of its soft front.
const GLINT_FRONT: f32 = 3.0;
/// Cells the light rests on at the end: about the findings entry.
const GLINT_REST: u16 = 12;
/// The part of its time it runs; the rest of it fades out in place.
const GLINT_RUN: f32 = 0.75;

/// Where the glint over `rect` comes to rest: its last cells, on the side
/// away from the screen edge it started at.
fn glint_rest(rect: Rect, screen: Rect) -> Rect {
    let width = rect.width.min(GLINT_REST);
    let x = if rect.x > screen.x {
        rect.x
    } else {
        rect.right() - width
    };
    Rect { x, width, ..rect }
}

/// The glint: a light with a short tail runs over the area (from its right
/// end with `from_right`), then fades where it stops. It lights the panel's
/// own cells only: the band's half row in the foreground, or, where the
/// edge is the entries' row, the background (weaker, so text stays
/// readable) and the underline. Whatever lies over the panel is left alone.
fn glint(theme: &Theme, from_right: bool) -> Effect {
    let (band, accent, line) = (theme.surface_raised, theme.accent, theme.text_disabled);
    let timer = u32::try_from(Kind::Glint.duration().as_millis()).unwrap_or(u32::MAX);
    fx::effect_fn((), timer, move |(), cx, cells| {
        let at = cx.alpha();
        let run = (at / GLINT_RUN).min(1.0);
        // Ease out: it arrives rather than hits.
        let run = 1.0 - (1.0 - run) * (1.0 - run);
        let fade = ((1.0 - at) / (1.0 - GLINT_RUN)).min(1.0);
        let area = cx.area;
        let rest = f32::from(area.width.min(GLINT_REST)) / 2.0;
        let head = run * (f32::from(area.width) - rest);
        for (pos, cell) in cells {
            let from = if from_right {
                area.right().saturating_sub(pos.x + 1)
            } else {
                pos.x.saturating_sub(area.x)
            };
            let off = f32::from(from) - head;
            // Behind the head the tail, before it a soft front; at rest
            // both ends close in on the entry.
            let tail = GLINT_TAIL + (rest - GLINT_TAIL) * run * run;
            let front = GLINT_FRONT + (rest - GLINT_FRONT) * run * run;
            let reach = if off < 0.0 { tail } else { front };
            let light = (1.0 - off.abs() / reach).max(0.0) * fade;
            if light <= 0.0 {
                continue;
            }
            if cell.fg == band && cell.bg != band {
                cell.set_fg(mix_rgb(accent, band, light * 0.9));
            } else if cell.bg == band {
                cell.set_bg(mix_rgb(accent, band, light * 0.28));
                if cell.modifier.contains(Modifier::UNDERLINED) {
                    cell.underline_color = mix_rgb(accent, line, light);
                }
            }
        }
    })
}

/// [`mix`] for colours of any depth: an indexed one by its xterm RGB.
fn mix_rgb(a: Color, b: Color, t: f32) -> Color {
    let rgb = |c: Color| match c {
        Color::Indexed(i) => {
            let crate::theme::color::Rgb(r, g, b) = crate::theme::color::xterm_rgb(i);
            Color::Rgb(r, g, b)
        }
        other => other,
    };
    mix(rgb(a), rgb(b), t)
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
        cell.underline_color = q(cell.underline_color);
    }
}

pub mod outro;
#[cfg(test)]
mod scenes;
#[cfg(test)]
mod tests;
