//! The start sign: thunder, the HEXE sign, the project picker sliding out
//! from under it, and the easter eggs (`docs/ux/projects.md` §12).
//!
//! It is a **state machine over procedurally animated art** (F8):
//!
//! - [`State`] and [`Event`]: `Storm → Ignite → Alive → Rise → Idle`,
//!   `Idle → Egg(kind) → Return → Idle`, and `Leave` once a project is
//!   being opened. Every event is valid in every state.
//! - The sign is a set of [`Grain`]s, one per half cell of the letters.
//!   A state never sets a grain's position or colour: it sets an [`Aim`]
//!   (a target, a spring, a force, a colour), and a fixed-step simulation
//!   ([`DT`], independent of the frame rate) moves the grain. The eggs act
//!   on the same grains through the same aims.
//! - Everything else is a continuous value ([`Val`]) with one target per
//!   state, followed by a critically damped spring. Nothing is switched.
//! - Skipping raises the speed towards `Idle` ([`HASTE`]); it never cuts.
//! - Lightning is the one thing that starts at once.
//!
//! Drawing ([`Sign::paint`]) is a pure function of this state; the event
//! loop advances it ([`Sign::advance`]) between frames.

pub mod art;
mod eggs;
mod paint;
mod under;

use std::time::Duration;

pub use eggs::EggKind;
pub use paint::{still, Picture};
pub use under::{choose, Fx, Under};

use crate::theme::sign::{ramp, Ink, Kit, C};

/// Width of the sign in cells: the art and three cells of air each side.
pub const SW: u16 = 39;
/// Height of the sign in cells: the light stripe, one empty row, nine
/// rows of art, the light stripe.
pub const SH: u16 = 12;
/// Column of the art inside the sign.
pub const ART_X: u16 = 4;
/// Row of the art inside the sign.
pub const ART_Y: u16 = 2;

/// The simulation's step: constant, whatever the frame rate.
pub const DT: f32 = 1.0 / 120.0;
/// The most a grain moves per step, in cells (x) or half cells (y).
pub const MAX_STEP: f32 = 1.5;
/// The most a grain's colour or alpha changes per step (a channel, 0..=1).
pub const MAX_TINT: f32 = 0.1;
/// Seconds a skip takes to arrive in `Idle`.
pub const HASTE: f32 = 0.25;
/// Clicks on the art that start an egg, and the seconds they must fit in.
pub const EGG_CLICKS: usize = 5;
const CLICK_WINDOW: f32 = 1.6;

/// Seconds of each state of the start.
const STORM: f32 = 1.45;
const IGNITE: f32 = 1.65;
const ALIVE: f32 = 2.1;
const RISE: f32 = 1.0;
/// When lightning strikes in `Storm`; the third bolt starts `Ignite`.
pub const STRIKES: [f32; 3] = [0.25, 0.80, STORM];

/// Frame time while something moves, and while the sign only idles.
pub const FRAME_LIVE: Duration = Duration::from_millis(33);
/// Frame time in `Idle`: the light stripe and the effect under the letters.
pub const FRAME_IDLE: Duration = Duration::from_millis(80);

/// A point or vector: x in cells, y in half cells (about square).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct V(pub f32, pub f32);

impl V {
    fn add(self, o: V) -> V {
        V(self.0 + o.0, self.1 + o.1)
    }
    fn sub(self, o: V) -> V {
        V(self.0 - o.0, self.1 - o.1)
    }
    fn scale(self, k: f32) -> V {
        V(self.0 * k, self.1 * k)
    }
    fn len(self) -> f32 {
        self.0.hypot(self.1)
    }
}

/// A small seeded generator (splitmix64): the sign's only randomness.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator for `seed`.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// A float in 0..1.
    pub fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// A float in `a..b`.
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    /// An integer in `0..n` (0 for `n == 0`).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    /// True with probability `p`.
    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
}

/// A hash of two integers to 0..1 (value noise, scrambles).
pub(crate) fn hash(x: i32, y: i32) -> f32 {
    let mut n = (x as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as u32).wrapping_mul(668_265_263));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xffff) as f32 / 65535.0
}

pub(crate) fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}
/// 0 before `a`, 1 after `b`, linear between.
pub(crate) fn span(t: f32, a: f32, b: f32) -> f32 {
    clamp01((t - a) / (b - a))
}
/// Smoothstep.
pub(crate) fn ease(u: f32) -> f32 {
    u * u * (3.0 - 2.0 * u)
}

/// Where the sign and the picker sit on a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geom {
    /// Screen width in cells.
    pub w: u16,
    /// Screen height in cells.
    pub h: u16,
    /// The sign's left column.
    pub sx: u16,
    /// The sign's top row during the storm (the middle).
    pub mid: u16,
    /// The sign's top row once it has risen.
    pub top: u16,
    /// The picker's box under the risen sign: x0, y0, x1, y1 in cells
    /// (falling things land on it).
    pub floor: (u16, u16, u16, u16),
}

impl Geom {
    /// The smallest screen the moving sign is shown on.
    pub const MIN: (u16, u16) = (60, 22);
    /// The picker height the block is placed for (as at 80×24).
    pub const PICKER_ROWS: u16 = 11;

    /// The layout for a `w`×`h` screen with a picker `picker_h` rows high
    /// and `picker_w` wide; `None` when the sign and the list do not fit.
    pub fn new(w: u16, h: u16, picker_w: u16, picker_h: u16) -> Option<Self> {
        if w < Self::MIN.0 || h < Self::MIN.1 {
            return None;
        }
        // The sign and the picker are one block, a little above the
        // middle of a tall screen. Its place is worked out for a picker
        // of a fixed height, so it does not jump while the list grows
        // and shrinks with the filter.
        let free = (h - 1).saturating_sub(SH + Self::PICKER_ROWS);
        let top = free * 2 / 5;
        let mid = ((h - SH) / 2).saturating_sub(1).max(1);
        let pw = picker_w.min(w);
        let px = (w - pw) / 2;
        let py = top + SH;
        Some(Self {
            w,
            h,
            sx: (w - SW) / 2,
            mid,
            top,
            floor: (px, py, px + pw, (py + picker_h).min(h)),
        })
    }

    /// The sign's top edge in half cells for `lift` (0 middle, 1 risen).
    fn oy(&self, lift: f32) -> i32 {
        let (mid, top) = (f32::from(self.mid), f32::from(self.top));
        (2.0 * (mid + (top - mid) * clamp01(lift))).round() as i32
    }
}

/// The sign's states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Thunder over an empty screen.
    Storm,
    /// The third bolt hits: the sign blends in, retro-futuristic.
    Ignite,
    /// The effects come on: the light stripe, what lives under the letters.
    Alive,
    /// The sign moves up and the picker slides out from under it.
    Rise,
    /// The living sign over the picker.
    Idle,
    /// An easter egg has the grains.
    Egg(EggKind),
    /// The grains get their homes back.
    Return,
    /// A project is being opened: everything calms down.
    Leave,
}

impl State {
    /// True during the start (before `Idle` was first reached).
    pub fn starting(self) -> bool {
        matches!(
            self,
            State::Storm | State::Ignite | State::Alive | State::Rise
        )
    }
}

/// What can happen to the sign. Every event is valid in every state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// One simulation step of time ([`DT`]).
    Tick,
    /// Esc, Enter, Space or a left click during the start.
    Skip,
    /// A left click on the art, at this screen cell.
    Click {
        /// Column.
        x: u16,
        /// Row.
        y: u16,
    },
    /// The screen or the picker's box changed.
    Resize(Geom),
    /// A project was picked and is being opened.
    Opened,
    /// The pick was refused: the picker stays.
    Refused,
}

/// The continuous values. Each follows its state's target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Val {
    /// Retro colours (1) or the theme's (0).
    Retro,
    /// Scan lines over the letters.
    Scan,
    /// The floor grid behind the sign.
    Floor,
    /// How much of the light stripe is drawn.
    Stripe,
    /// Power of the light running along the stripe.
    Run,
    /// Strength of the effect under the letters.
    Under,
    /// The art's own drips under the letters.
    Drips,
    /// Height of the sign: 0 in the middle, 1 at the top.
    Lift,
    /// How far the picker is out.
    Picker,
    /// Presence of the running egg's props.
    Egg,
    /// The egg's own slow value: the moon, the hole, the rain.
    Aux,
    /// The hexdump egg's panel.
    Panel,
    /// White heat after the strike.
    Heat,
    /// Sparks crawling over the letters.
    Crackle,
    /// Pace of the idle effects (calm in `Leave`).
    Pace,
}

const VALS: usize = 15;
/// How fast each value follows (1/s; settles in about 6/ω seconds).
const OMEGA: [f32; VALS] = [
    4.0, 6.0, 4.0, 3.3, 4.0, 5.0, 5.0, 6.5, 6.0, 8.0, 3.5, 7.0, 5.0, 2.6, 4.0,
];
/// The follow speed while a skip is in flight: there within [`HASTE`].
const OMEGA_HASTE: f32 = 34.0;

/// A value following its target as a critically damped spring.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Follow {
    x: f32,
    v: f32,
}

impl Follow {
    fn step(&mut self, target: f32, omega: f32) {
        let a = omega * omega * (target - self.x) - 2.0 * omega * self.v;
        self.v += a * DT;
        self.x += self.v * DT;
    }
}

/// One half cell of the letters.
#[derive(Debug, Clone, PartialEq)]
pub struct Grain {
    /// Its place in the resting sign, relative to the sign's top left.
    pub home: V,
    /// Where it is.
    pub pos: V,
    /// How fast it moves, per second.
    pub vel: V,
    /// Its colour.
    pub col: C,
    /// How visible it is.
    pub alpha: f32,
    /// Its cell of the art: column, row.
    pub cell: (u8, u8),
    /// The lower half of its cell.
    pub lower: bool,
    /// Its character in the art.
    pub ch: char,
    /// Drawn as a hex digit (the hexdump egg).
    pub digit: bool,
    /// Its colour in the theme's look.
    base: C,
    /// Its colour in the retro look.
    retro: C,
    /// Where it waits during the storm.
    spawn: V,
    /// Seconds into `Ignite` when it comes in.
    wake: f32,
}

impl Grain {
    /// True when it sits at home, still.
    pub fn resting(&self) -> bool {
        self.pos.sub(self.home).len() < 0.08 && self.vel.len() < 1.5
    }
    /// Its colour at home in the theme's look.
    pub fn base(&self) -> C {
        self.base
    }
}

/// What a state or an egg wants of one grain for the next step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aim {
    /// Where the spring pulls it.
    pub to: V,
    /// The spring's angular frequency (0: no spring).
    pub w: f32,
    /// Its damping ratio (1: critical).
    pub z: f32,
    /// Linear drag (1/s), for free flight.
    pub drag: f32,
    /// A force on top (acceleration, per second squared).
    pub force: V,
    /// The colour it turns to.
    pub col: C,
    /// The visibility it turns to.
    pub alpha: f32,
    /// Drawn as a hex digit.
    pub digit: bool,
}

/// One lightning bolt: its lit half cells (screen x, y, brightness).
type Bolt = Vec<(i16, i16, f32)>;

/// A click's chips of gold: age, screen cell, seed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Chip {
    age: f32,
    x: f32,
    y: f32,
    seed: u64,
}

/// The start sign.
#[derive(Debug)]
pub struct Sign {
    kit: Kit,
    geom: Geom,
    state: State,
    /// Seconds in this state.
    t: f32,
    /// Seconds since the storm began.
    clock: f32,
    /// What lives in the sign, and its time not simulated yet.
    fx: Fx,
    fx_owed: f32,
    /// Seconds of haste left after a skip.
    haste: f32,
    vals: [Follow; VALS],
    grains: Vec<Grain>,
    aims: Vec<Aim>,
    bolts: [Bolt; 3],
    /// Seconds since each strike (`None`: not struck).
    strikes: [Option<f32>; 3],
    rng: Rng,
    /// Eggs not shown yet in this round.
    bag: Vec<EggKind>,
    /// Ages of the recent clicks on the art.
    clicks: Vec<f32>,
    chips: Vec<Chip>,
    egg: Option<eggs::Run>,
    /// Where the stripe's light is, and its extra speed after a click.
    phase: f32,
    kick: f32,
    /// Time not simulated yet.
    owed: f32,
}

impl Sign {
    /// A sign at the start of the storm, with the effect `under` in it;
    /// everything random about it grows from `seed`.
    pub fn new(kit: Kit, geom: Geom, under: Under, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let grains = grains(&kit);
        let aims = Vec::with_capacity(grains.len());
        let bolts = bolts(&geom, &mut rng);
        let mut s = Self {
            kit,
            geom,
            state: State::Storm,
            t: 0.0,
            clock: 0.0,
            fx: Fx::new(under, seed),
            fx_owed: 0.0,
            haste: 0.0,
            vals: [Follow::default(); VALS],
            grains,
            aims,
            bolts,
            strikes: [None; 3],
            rng,
            bag: Vec::new(),
            clicks: Vec::new(),
            chips: Vec::new(),
            egg: None,
            phase: 0.0,
            kick: 0.0,
            owed: 0.0,
        };
        let start = s.targets();
        for (f, x) in s.vals.iter_mut().zip(start) {
            f.x = x;
        }
        s
    }

    /// The state.
    pub fn state(&self) -> State {
        self.state
    }

    /// The layout it was built or last resized for.
    pub fn geom(&self) -> Geom {
        self.geom
    }

    /// A value, clamped to 0..=1.
    pub fn val(&self, v: Val) -> f32 {
        clamp01(self.vals[v as usize].x)
    }

    /// The grains.
    pub fn grains(&self) -> &[Grain] {
        &self.grains
    }

    /// The egg in flight, if any.
    #[cfg(test)]
    pub fn egg(&self) -> Option<EggKind> {
        match self.state {
            State::Egg(k) => Some(k),
            _ => None,
        }
    }

    /// True once the picker shows: it takes input from then on.
    pub fn picker_visible(&self) -> bool {
        self.val(Val::Picker) > 0.02
    }

    /// True once the picker is fully out (the mouse can hit its rows).
    pub fn picker_out(&self) -> bool {
        self.vals[Val::Picker as usize].x > 0.985
    }

    /// True while a skip is arriving in `Idle`.
    pub fn arriving(&self) -> bool {
        self.haste > 0.0
    }

    /// The sign's box on the screen right now.
    pub fn rect(&self) -> ratatui::layout::Rect {
        let row = self.geom.oy(self.val(Val::Lift)).div_euclid(2);
        ratatui::layout::Rect::new(self.geom.sx, u16::try_from(row).unwrap_or(0), SW, SH)
    }

    /// Draws the sign into `buf` (the whole screen is `area`).
    pub fn render(&self, buf: &mut ratatui::buffer::Buffer, area: ratatui::layout::Rect) {
        self.paint().render(&self.kit, buf, area);
    }

    /// Time until the next frame is worth drawing.
    pub fn frame(&self) -> Duration {
        let calm = matches!(self.state, State::Idle | State::Leave)
            && self.haste <= 0.0
            && self.egg.is_none()
            && self.chips.is_empty()
            && self.kick < 1.0
            && self.settled_vals();
        if calm {
            FRAME_IDLE
        } else {
            FRAME_LIVE
        }
    }

    fn settled_vals(&self) -> bool {
        let t = self.targets();
        self.vals
            .iter()
            .zip(t)
            .all(|(f, t)| (f.x - t).abs() < 0.01 && f.v.abs() < 0.05)
    }

    /// Advances the simulation by `elapsed` of real time, in whole steps
    /// of [`DT`] (what is left over is kept for the next call). A long
    /// pause is cut to half a second: the sign does not race to catch up.
    pub fn advance(&mut self, elapsed: Duration) {
        self.owed = (self.owed + elapsed.as_secs_f32()).min(0.5);
        while self.owed >= DT {
            self.owed -= DT;
            self.event(Event::Tick);
        }
    }

    /// Handles one event. Valid in every state.
    pub fn event(&mut self, event: Event) {
        match event {
            Event::Tick => self.tick(),
            Event::Skip => {
                if self.state.starting() {
                    self.enter(State::Idle);
                    self.haste = HASTE;
                }
            }
            Event::Click { x, y } => self.click(x, y),
            Event::Resize(geom) => {
                if geom != self.geom {
                    let moved = (geom.w, geom.h, geom.sx, geom.top)
                        != (self.geom.w, self.geom.h, self.geom.sx, self.geom.top);
                    self.geom = geom;
                    if moved {
                        self.bolts = bolts(&geom, &mut self.rng);
                        if matches!(self.state, State::Egg(_)) {
                            // The egg's world was built for the old screen.
                            self.enter(State::Return);
                        }
                    }
                }
            }
            Event::Opened => {
                if self.state != State::Leave {
                    self.enter(State::Leave);
                }
            }
            Event::Refused => {
                if self.state == State::Leave {
                    self.enter(State::Return);
                }
            }
        }
    }

    fn enter(&mut self, state: State) {
        self.state = state;
        self.t = 0.0;
    }

    fn click(&mut self, x: u16, y: u16) {
        if self.state != State::Idle {
            return;
        }
        self.kick = (self.kick + 40.0).min(140.0);
        let seed = self.rng.next();
        self.chips.push(Chip {
            age: 0.0,
            x: f32::from(x),
            y: f32::from(y),
            seed,
        });
        if self.chips.len() > 8 {
            self.chips.remove(0);
        }
        self.clicks.retain(|age| *age < CLICK_WINDOW);
        self.clicks.push(0.0);
        if self.clicks.len() < EGG_CLICKS || self.egg.is_some() {
            return;
        }
        self.clicks.clear();
        if self.bag.is_empty() {
            // A new round: every egg once, in a new order.
            let mut all = EggKind::ALL.to_vec();
            while !all.is_empty() {
                let i = self.rng.below(all.len());
                self.bag.push(all.swap_remove(i));
            }
        }
        let Some(kind) = self.bag.pop() else {
            return;
        };
        let at = V(
            f32::from(x) - f32::from(self.geom.sx),
            f32::from(y) * 2.0 - self.geom.oy(1.0) as f32,
        );
        self.egg = Some(eggs::Run::new(
            kind,
            &self.geom,
            &self.grains,
            at,
            &mut self.rng,
        ));
        self.enter(State::Egg(kind));
    }

    /// Each value's target in this state.
    fn targets(&self) -> [f32; VALS] {
        use State as S;
        let s = self.state;
        let on = |yes: bool| f32::from(u8::from(yes));
        let egg = matches!(s, S::Egg(_));
        let lit = !matches!(s, S::Storm | S::Ignite);
        let (aux, panel) = match (&self.egg, egg) {
            (Some(run), true) => run.wants(),
            _ => (0.0, 0.0),
        };
        let mut t = [0.0; VALS];
        t[Val::Retro as usize] = on(matches!(s, S::Storm | S::Ignite));
        t[Val::Scan as usize] = on(s == S::Ignite);
        t[Val::Floor as usize] = on(matches!(s, S::Ignite | S::Alive));
        t[Val::Stripe as usize] = on(lit && !egg);
        t[Val::Run as usize] = on(lit && !egg && s != S::Leave);
        t[Val::Under as usize] = if s == S::Leave { 0.45 } else { on(lit && !egg) };
        t[Val::Drips as usize] = on(!lit);
        t[Val::Lift as usize] = on(!matches!(s, S::Storm | S::Ignite | S::Alive));
        t[Val::Picker as usize] = t[Val::Lift as usize];
        t[Val::Egg as usize] = on(egg);
        t[Val::Aux as usize] = aux;
        t[Val::Panel as usize] = panel;
        t[Val::Pace as usize] = if s == S::Leave { 0.3 } else { 1.0 };
        t
    }

    fn tick(&mut self) {
        let hasty = self.haste > 0.0;
        self.haste = (self.haste - DT).max(0.0);
        let before = self.t;
        self.t += DT;
        // Time moves the start along, and ends an egg.
        match self.state {
            State::Storm => {
                for (i, at) in STRIKES.iter().enumerate().take(2) {
                    if before < *at && self.t >= *at {
                        self.strikes[i] = Some(0.0);
                    }
                }
                if self.t >= STORM {
                    self.enter(State::Ignite);
                    // The strike: the one thing that starts at once.
                    self.strikes[2] = Some(0.0);
                    self.vals[Val::Heat as usize].x = 1.0;
                    self.vals[Val::Crackle as usize].x = 1.0;
                }
            }
            State::Ignite if self.t >= IGNITE => self.enter(State::Alive),
            State::Alive if self.t >= ALIVE => self.enter(State::Rise),
            State::Rise if self.t >= RISE => self.enter(State::Idle),
            State::Egg(_) => {
                if self.egg.as_ref().is_none_or(|e| self.t >= e.len()) {
                    self.enter(State::Return);
                }
            }
            State::Return => {
                let home = self.t >= 0.5 && self.grains.iter().all(Grain::resting);
                if home || self.t >= 3.0 {
                    self.enter(State::Idle);
                }
            }
            _ => {}
        }
        // A skip also hurries a bolt in flight away.
        let pace = if hasty { 4.0 } else { 1.0 };
        for age in self.strikes.iter_mut().flatten() {
            *age += DT * pace;
        }
        let targets = self.targets();
        for (i, (f, target)) in self.vals.iter_mut().zip(targets).enumerate() {
            let omega = if hasty { OMEGA_HASTE } else { OMEGA[i] };
            f.step(target, omega);
        }
        self.clock += DT;
        // The effect in the sign runs on from the strike, also during an
        // egg, so it comes back alive.
        if self.state != State::Storm {
            self.fx_owed += DT * self.val(Val::Pace);
            while self.fx_owed >= under::STEP {
                self.fx_owed -= under::STEP;
                self.fx.step();
            }
        }
        self.kick *= 1.0 - 3.0 * DT;
        self.phase += DT * (26.0 * self.val(Val::Pace) + self.kick);
        for age in &mut self.clicks {
            *age += DT;
        }
        for chip in &mut self.chips {
            chip.age += DT;
        }
        self.chips.retain(|c| c.age < 0.7);
        self.aim(hasty);
        let active = matches!(self.state, State::Egg(_));
        let aux = self.val(Val::Aux);
        if let Some(mut run) = self.egg.take() {
            run.step(
                active,
                &self.kit,
                &self.geom,
                &self.grains,
                &mut self.aims,
                aux,
                &mut self.rng,
            );
            // Its props stay until they have faded.
            let gone = !active && self.vals[Val::Egg as usize].x < 0.02;
            if !gone {
                self.egg = Some(run);
            }
        }
        self.integrate(hasty);
    }

    /// The states' own aims: home, in the state's colours.
    fn aim(&mut self, hasty: bool) {
        let (retro, heat) = (self.val(Val::Retro), self.val(Val::Heat));
        let peak = self.kit.peak;
        let (state, t) = (self.state, self.t);
        self.aims.clear();
        self.aims.extend(self.grains.iter().map(|g| {
            let waiting = match state {
                State::Storm => true,
                State::Ignite => t < g.wake,
                _ => false,
            };
            let (w, z) = match state {
                _ if hasty => (OMEGA_HASTE, 1.0),
                State::Return => (7.0, 0.62),
                _ => (9.0, 1.0),
            };
            Aim {
                to: if waiting { g.spawn } else { g.home },
                w,
                z,
                drag: 0.0,
                force: V::default(),
                col: g.base.mix(g.retro, retro).mix(peak, heat * 0.9),
                alpha: if waiting { 0.0 } else { 1.0 },
                digit: false,
            }
        }));
    }

    /// One step of the spring-damper simulation.
    fn integrate(&mut self, hasty: bool) {
        let tint = if hasty { MAX_TINT } else { DT * 9.0 };
        let vmax = MAX_STEP / DT;
        for (g, a) in self.grains.iter_mut().zip(&self.aims) {
            let d = a.to.sub(g.pos);
            let acc = d
                .scale(a.w * a.w)
                .sub(g.vel.scale(2.0 * a.z * a.w + a.drag))
                .add(a.force);
            g.vel = g.vel.add(acc.scale(DT));
            let speed = g.vel.len();
            if speed > vmax {
                g.vel = g.vel.scale(vmax / speed);
            }
            g.pos = g.pos.add(g.vel.scale(DT));
            g.col = g.col.approach(a.col, tint.min(MAX_TINT));
            g.alpha += (a.alpha - g.alpha).clamp(-tint, tint);
            g.digit = a.digit;
        }
    }

    /// The picture of this state.
    pub fn paint(&self) -> Picture {
        paint::paint(self)
    }
}

/// The grains of the letters, waiting off to the sides for the strike.
fn grains(kit: &Kit) -> Vec<Grain> {
    let accent = kit.c(Ink::Accent);
    let body = [
        accent.mix(kit.c(Ink::Hot), 0.35),
        accent,
        accent.mix(kit.c(Ink::Deep), 0.25),
    ];
    let halo = accent.mix(kit.bg, 0.55);
    let retro = [kit.c(Ink::Gold), accent, kit.c(Ink::Mag)];
    let retro_halo = kit.c(Ink::Mag).mix(kit.bg, 0.6);
    let grid = art::grid();
    let mut out = Vec::new();
    for (y, row) in grid.iter().enumerate().take(art::BODY) {
        let yf = y as f32;
        // Rows come in one after the other, the middle first.
        let need = 0.12 + 0.62 * (yf - 3.0).abs() / 6.0 + 0.1 * ((y * 7) % 5) as f32 / 5.0;
        let side = if y % 2 == 1 { 14.0 } else { -14.0 };
        for (x, ch) in row.iter().enumerate() {
            let (up, down) = art::halves(*ch);
            let solid = art::solid(*ch);
            for (k, on) in [up, down].into_iter().enumerate() {
                if !on {
                    continue;
                }
                let home = V(
                    f32::from(ART_X) + x as f32,
                    (f32::from(ART_Y) + yf) * 2.0 + k as f32,
                );
                let spawn = V(home.0 + side, home.1);
                out.push(Grain {
                    home,
                    pos: spawn,
                    vel: V::default(),
                    col: kit.bg,
                    alpha: 0.0,
                    // The art is 31×9: both fit.
                    cell: (x as u8, y as u8),
                    lower: k == 1,
                    ch: *ch,
                    digit: false,
                    base: if solid {
                        ramp(&body, (yf + 0.5) / art::BODY as f32)
                    } else {
                        halo
                    },
                    retro: if solid {
                        ramp(&retro, yf / 4.2)
                    } else {
                        retro_halo
                    },
                    spawn,
                    wake: need * 0.7 * (IGNITE - 0.3),
                });
            }
        }
    }
    out
}

/// The three bolts: two into the distance, the third onto the sign.
fn bolts(geom: &Geom, rng: &mut Rng) -> [Bolt; 3] {
    let (w, h) = (f32::from(geom.w), f32::from(geom.h));
    let cx = w / 2.0;
    let hit = f32::from(geom.mid) * 2.0 + 7.0;
    [
        bolt(rng, w * 0.16, w * 0.30, h * 1.5, 2),
        bolt(rng, w * 0.87, w * 0.72, h * 1.6, 2),
        bolt(rng, cx + 9.0, cx, hit, 3),
    ]
}

/// One bolt from the top at `x0` down to (`x1`, `y1`), with `forks`.
fn bolt(rng: &mut Rng, x0: f32, x1: f32, y1: f32, forks: usize) -> Bolt {
    let mut pts = vec![(x0, 0.0), (x1, y1)];
    let mut amp = 9.0;
    while amp > 0.8 {
        let mut next = Vec::with_capacity(pts.len() * 2);
        for pair in pts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            next.push(a);
            next.push(((a.0 + b.0) / 2.0 + rng.range(-amp, amp), (a.1 + b.1) / 2.0));
        }
        if let Some(last) = pts.last() {
            next.push(*last);
        }
        pts = next;
        amp *= 0.52;
    }
    let mut lines = vec![(pts.clone(), 1.0)];
    for _ in 0..forks {
        let i = pts.len() / 5 + rng.below((pts.len() * 3 / 4).saturating_sub(pts.len() / 5).max(1));
        let Some(&(mut x, mut y)) = pts.get(i) else {
            continue;
        };
        let d = if rng.chance(0.5) { 1.0 } else { -1.0 };
        let mut fork = vec![(x, y)];
        for _ in 0..9 {
            x += d * rng.range(0.4, 2.6);
            y += rng.range(1.0, 2.6);
            fork.push((x, y));
        }
        lines.push((fork, 0.5));
    }
    let mut lit: std::collections::HashMap<(i16, i16), f32> = std::collections::HashMap::new();
    let mut put = |x: i32, y: i32, k: f32| {
        if let (Ok(x), Ok(y)) = (i16::try_from(x), i16::try_from(y)) {
            let e = lit.entry((x, y)).or_insert(0.0);
            *e = e.max(k);
        }
    };
    for (line, k) in &lines {
        for pair in line.windows(2) {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            let n = ((ax - bx).abs().max((ay - by).abs()) * 2.0) as i32 + 1;
            for j in 0..=n {
                let u = j as f32 / n as f32;
                let (x, y) = ((ax + (bx - ax) * u) as i32, (ay + (by - ay) * u) as i32);
                put(x, y, *k);
                for (dx, g) in [(1, 0.3), (2, 0.13), (3, 0.06)] {
                    put(x - dx, y, g * k);
                    put(x + dx, y, g * k);
                }
            }
        }
    }
    let mut out: Bolt = lit.into_iter().map(|((x, y), k)| (x, y, k)).collect();
    // A fixed order: the picture must not depend on the map's.
    out.sort_by_key(|(x, y, _)| (*y, *x));
    out
}

#[cfg(test)]
mod tests;
