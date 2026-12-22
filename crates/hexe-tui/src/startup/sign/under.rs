//! What lives in the sign, behind the letters: the seven effects the user
//! kept (F9), generated from a seed (F12). Each fills the whole inside of
//! the sign ([`W`]×[`H`] half cells), is simulated in fixed steps
//! ([`STEP`]) and never loops; the sign fades it with its `Under` value
//! and keeps it running during an egg, so it comes back alive.
//!
//! [`choose`] is the one place that decides which effect a start gets
//! (one at random, none twice before all were shown), so a setting can
//! take its place later.

use std::f32::consts::TAU;
use std::path::Path;

use super::{art, hash, Rng};
use crate::theme::sign::{ramp, Ink, Kit, C};

/// Width of the field in half cells (the sign without its stripe).
pub const W: usize = 37;
/// Height of the field in half cells (ten rows).
pub const H: usize = 20;
/// The letters span these half rows of the field; the ground starts at
/// [`L1`].
const L0: i32 = 2;
const L1: i32 = 12;
/// Seconds per simulation step of an effect.
pub const STEP: f32 = 1.0 / 30.0;

const WI: i32 = W as i32;
const HI: i32 = H as i32;

/// An effect in the sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Under {
    /// Night water: swells, rain rings, a moon, the letters reflected.
    Mirror,
    /// A board that routes itself.
    Circuit,
    /// A signal that tears, calm and storm.
    Glitch,
    /// Glitter in a turning wind.
    Stardust,
    /// A land that is different every time.
    Horizon,
    /// Charge builds up and jumps.
    Tesla,
    /// Live signals with afterglow.
    Scope,
}

impl Under {
    /// All of them.
    pub const ALL: [Under; 7] = [
        Under::Mirror,
        Under::Circuit,
        Under::Glitch,
        Under::Stardust,
        Under::Horizon,
        Under::Tesla,
        Under::Scope,
    ];

    /// Its number in the preview (`logo_fx.py`), which the state file uses.
    pub fn number(self) -> u8 {
        match self {
            Under::Mirror => 1,
            Under::Circuit => 3,
            Under::Glitch => 7,
            Under::Stardust => 8,
            Under::Horizon => 9,
            Under::Tesla => 11,
            Under::Scope => 12,
        }
    }

    /// The effect with preview number `n`.
    pub fn numbered(n: u8) -> Option<Under> {
        Self::ALL.into_iter().find(|u| u.number() == n)
    }

    /// Its name.
    #[cfg(test)]
    pub fn name(self) -> &'static str {
        match self {
            Under::Mirror => "Mirror",
            Under::Circuit => "Circuit",
            Under::Glitch => "Glitch",
            Under::Stardust => "Stardust",
            Under::Horizon => "Horizon",
            Under::Tesla => "Tesla",
            Under::Scope => "Oscilloscope",
        }
    }
}

/// Which effect this start gets: the next of a shuffled round kept in
/// `state` (a small file under the data directory), or one at random
/// without it. The one place that decides, so a setting can take over
/// later. Reads and writes `state`: call it off the UI thread.
pub fn choose(state: Option<&Path>, seed: u64) -> Under {
    let mut rng = Rng::new(seed);
    let mut left: Vec<Under> = state
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| {
            s.split_whitespace()
                .filter_map(|n| n.parse().ok().and_then(Under::numbered))
                .take(Under::ALL.len())
                .collect()
        })
        .unwrap_or_default();
    if left.is_empty() {
        let mut all = Under::ALL.to_vec();
        while !all.is_empty() {
            let i = rng.below(all.len());
            left.push(all.swap_remove(i));
        }
    }
    let pick = left.pop().unwrap_or(Under::Mirror);
    if let Some(p) = state {
        let text: Vec<String> = left.iter().map(|u| u.number().to_string()).collect();
        // Losing this only repeats an effect sooner.
        if let Err(e) = std::fs::write(p, text.join(" ")) {
            tracing::debug!("start sign state not written: {e}");
        }
    }
    pick
}

/// The half cells an effect painted.
#[derive(Debug, Clone, PartialEq)]
pub struct Field(Vec<Option<C>>);

impl Field {
    fn new() -> Self {
        Self(vec![None; W * H])
    }
    /// The colour at (`x`, `y`), if painted.
    pub fn at(&self, x: usize, y: usize) -> Option<C> {
        if x < W && y < H {
            self.0.get(y * W + x).copied().flatten()
        } else {
            None
        }
    }
    fn slot(&mut self, x: i32, y: i32) -> Option<&mut Option<C>> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        (x < W && y < H)
            .then(|| self.0.get_mut(y * W + x))
            .flatten()
    }
    fn set(&mut self, x: i32, y: i32, c: C) {
        if let Some(s) = self.slot(x, y) {
            *s = Some(c);
        }
    }
    /// Paints `c` over what is there (or `bg`) at strength `a`.
    fn over(&mut self, x: i32, y: i32, bg: C, c: C, a: f32) {
        if let Some(s) = self.slot(x, y) {
            *s = Some(s.unwrap_or(bg).mix(c, a));
        }
    }
    fn unless_set(&mut self, x: i32, y: i32, c: C) {
        if let Some(s) = self.slot(x, y) {
            s.get_or_insert(c);
        }
    }
    fn has(&self, x: i32, y: i32) -> bool {
        usize::try_from(x)
            .ok()
            .zip(usize::try_from(y).ok())
            .is_some_and(|(x, y)| self.at(x, y).is_some())
    }
    /// The letters always win: every half cell behind a letter or next
    /// to one (the eight cells around it) is taken back towards the
    /// background until its lightness is at least [`MIN_CONTRAST`] away
    /// from those letters', so no sun, bolt or spark reads as part of
    /// HEXE or swallows it.
    fn yield_to_letters(&mut self, kit: &Kit, body: &[C; 3]) {
        let bg = kit.bg;
        for y in 0..H as i32 {
            for x in 0..W as i32 {
                let Some(c) = self.0[y as usize * W + x as usize] else {
                    continue;
                };
                // The letters' lightness around this cell.
                let (lx, row) = (x - 3, (y - L0).div_euclid(2));
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                for dx in -1..=1 {
                    for half in (row - 1) * 2..(row + 2) * 2 {
                        if let Some(l) = letter(body, lx + dx, half) {
                            lo = lo.min(l.light());
                            hi = hi.max(l.light());
                        }
                    }
                }
                if lo > hi {
                    continue;
                }
                let clear = |c: C| {
                    let l = c.light();
                    (l - lo).abs() >= MIN_CONTRAST && (l - hi).abs() >= MIN_CONTRAST
                };
                let tamed = (0..=10)
                    .rev()
                    .map(|k| bg.mix(c, k as f32 / 10.0))
                    .find(|c| clear(*c))
                    .unwrap_or(bg);
                self.0[y as usize * W + x as usize] = Some(tamed);
            }
        }
    }

    /// A soft dot of radius `r`.
    fn glow(&mut self, x: f32, y: f32, bg: C, c: C, k: f32, r: i32) {
        for dx in -r..=r {
            for dy in -r..=r {
                let d = (dx as f32).hypot(dy as f32);
                if d <= r as f32 + 0.3 {
                    let a = if d == 0.0 { k } else { k * 0.35 / d };
                    self.over(x as i32 + dx, y as i32 + dy, bg, c, a);
                }
            }
        }
    }
}

/// True where a letter's half cell is solid (x 0..31, y 0..10).
fn solid(x: i32, y: i32) -> bool {
    let (Ok(ux), Ok(uy)) = (usize::try_from(x), usize::try_from(y)) else {
        return false;
    };
    if ux >= art::W || uy >= art::BODY * 2 {
        return false;
    }
    let ch = art::at(ux, uy / 2);
    let (up, down) = art::halves(ch);
    art::solid(ch) && if uy % 2 == 0 { up } else { down }
}

/// The colour of a letter's half cell (x 0..31, y 0..10), if it is solid.
fn letter(body: &[C; 3], x: i32, y: i32) -> Option<C> {
    solid(x, y).then(|| ramp(body, ((y / 2) as f32 + 0.5) / art::BODY as f32))
}

fn body(kit: &Kit) -> [C; 3] {
    let accent = kit.c(Ink::Accent);
    [
        accent.mix(kit.c(Ink::Hot), 0.35),
        accent,
        accent.mix(kit.c(Ink::Deep), 0.25),
    ]
}

/// The least difference in lightness between a letter and what an
/// effect paints behind it or next to it.
pub const MIN_CONTRAST: f32 = 0.25;

/// Smooth value noise.
fn noise(x: f32, y: f32) -> f32 {
    let (a, b) = (x.floor(), y.floor());
    let (u, v) = (x - a, y - b);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    let q = |i: f32, j: f32| hash(i as i32, j as i32);
    (q(a, b) * (1.0 - u) + q(a + 1.0, b) * u) * (1.0 - v)
        + (q(a, b + 1.0) * (1.0 - u) + q(a + 1.0, b + 1.0) * u) * v
}

/// Most rain rings, glitch bands and blocks, bolts and sparks alive.
const MAX_RINGS: usize = 12;
const MAX_TRACES: usize = 17;
const MAX_SIGNALS: usize = 8;
const MAX_BANDS: usize = 24;
const MAX_DUST: usize = 192;
const MAX_ARCS: usize = 10;
/// Seconds the Glitch effect holds its colour split (the flash limit).
const SPLIT_HOLD: f32 = 0.45;
const MAX_SPARKS: usize = 64;

#[derive(Debug, Clone)]
struct Trace {
    p: Vec<(i32, i32)>,
    born: f32,
    life: f32,
    v: f32,
    c: Ink,
    sig: Vec<f32>,
    next: f32,
    hit: f32,
}

#[derive(Debug, Clone)]
struct Channel {
    f: [(f32, f32, f32); 3],
    y: f32,
    a: f32,
    c: Ink,
    kind: usize,
}

/// A bolt: its lines (points, weight), seconds left, its life, its end.
type Arc = (Vec<(Vec<(f32, f32)>, f32)>, f32, f32, (f32, f32));

#[derive(Debug, Clone)]
enum Inner {
    Mirror {
        swells: Vec<(f32, f32, f32, f32)>,
        rings: Vec<(f32, f32, f32)>,
        next: f32,
        stars: Vec<(i32, i32, f32, f32)>,
        moon: (f32, f32, f32),
        meteor: Option<(f32, f32, f32)>,
        when: f32,
    },
    Circuit {
        traces: Vec<Trace>,
        next: f32,
    },
    Glitch {
        bands: Vec<(i32, i32, i32, f32, i32)>,
        blocks: Vec<(i32, i32, i32, f32, Ink)>,
        next: f32,
        power: f32,
        /// How far the colours split, and when that last changed: it is
        /// held a while, so the whole picture never flickers.
        split: i32,
        held: f32,
    },
    Stardust {
        p: Vec<[f32; 8]>,
        g: f32,
        turn: f32,
        pal: [Ink; 4],
    },
    Horizon {
        far: Vec<f32>,
        near: Vec<f32>,
        sun: f32,
        sr: f32,
        city: bool,
        v: f32,
        b: Vec<i32>,
        stars: Vec<(i32, i32, f32)>,
        pal: (Ink, Ink),
        shot: Option<(f32, f32, f32, f32)>,
        when: f32,
        bump: f32,
        /// The sun is ice blue (else pink): never the letters' orange.
        ice: bool,
    },
    Tesla {
        arcs: Vec<Arc>,
        next: f32,
        sparks: Vec<[f32; 5]>,
        c: Ink,
    },
    Scope {
        ch: Vec<Channel>,
        old: Vec<Option<(Ink, f32)>>,
        next: f32,
        beat: f32,
    },
}

/// One running effect.
#[derive(Debug, Clone)]
pub struct Fx {
    kind: Under,
    r: Rng,
    t: f32,
    /// Its own corner of the noise.
    k: f32,
    /// The letters' half cells in field coordinates.
    letters: Vec<(i32, i32)>,
    mask: Vec<bool>,
    inner: Inner,
}

impl Fx {
    /// The effect `kind` grown from `seed`.
    pub fn new(kind: Under, seed: u64) -> Self {
        let mut r = Rng::new(seed ^ 0x5157_0000);
        let k = r.below(9999) as f32;
        let mut letters = Vec::new();
        let mut mask = vec![false; W * H];
        for y in 0..10 {
            for x in 0..art::W as i32 {
                if solid(x, y) {
                    letters.push((x + 3, y + L0));
                    if let Some(m) = mask.get_mut((y + L0) as usize * W + (x + 3) as usize) {
                        *m = true;
                    }
                }
            }
        }
        let mut fx = Self {
            kind,
            r,
            t: 0.0,
            k,
            letters,
            mask,
            inner: Inner::Circuit {
                traces: Vec::new(),
                next: 0.0,
            },
        };
        fx.setup();
        fx
    }

    /// How many things it keeps alive (rings, traces, grains, bolts): the
    /// tests hold this bounded.
    #[cfg(test)]
    pub fn load(&self) -> usize {
        match &self.inner {
            Inner::Mirror { rings, .. } => rings.len(),
            Inner::Circuit { traces, .. } => {
                traces.len() + traces.iter().map(|t| t.sig.len()).sum::<usize>()
            }
            Inner::Glitch { bands, blocks, .. } => bands.len() + blocks.len(),
            Inner::Stardust { p, .. } => p.len(),
            Inner::Horizon { .. } => 0,
            Inner::Tesla { arcs, sparks, .. } => arcs.len() + sparks.len(),
            Inner::Scope { ch, .. } => ch.len(),
        }
    }

    fn is_letter(&self, x: i32, y: i32) -> bool {
        (0..WI).contains(&x)
            && (0..HI).contains(&y)
            && self
                .mask
                .get(y as usize * W + x as usize)
                .copied()
                .unwrap_or(false)
    }

    fn n(&self, x: f32, y: f32) -> f32 {
        noise(x + self.k, y + 40.0)
    }

    fn uniform(&mut self, a: f32, b: f32) -> f32 {
        self.r.range(a, b)
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> Option<T> {
        of.get(self.r.below(of.len())).copied()
    }

    /// Exponentially distributed waiting time at `rate` per second.
    fn expo(&mut self, rate: f32) -> f32 {
        -(1.0 - self.r.f()).max(1e-6).ln() / rate
    }

    fn gauss(&mut self, sd: f32) -> f32 {
        let (a, b) = (self.r.f().max(1e-6), self.r.f());
        (-2.0 * a.ln()).sqrt() * (TAU * b).cos() * sd
    }

    /// A letter cell with free space above (`side` -1) or below it (1).
    fn edge(&mut self, side: i32) -> (i32, i32) {
        let free: Vec<(i32, i32)> = self
            .letters
            .iter()
            .filter(|p| !self.is_letter(p.0, p.1 + side))
            .filter(|p| if side < 0 { p.1 < 5 } else { p.1 > 8 })
            .copied()
            .collect();
        self.pick(&free).unwrap_or((18, L1 - 1))
    }

    fn setup(&mut self) {
        self.inner = match self.kind {
            Under::Mirror => {
                let swells = (0..5)
                    .map(|_| {
                        let f = self.uniform(0.25, 1.3);
                        let sign = if self.r.chance(0.5) { -1.0 } else { 1.0 };
                        let v = self.uniform(0.4, 2.2) * sign;
                        (f, v, self.uniform(0.0, TAU), self.uniform(0.3, 1.0))
                    })
                    .collect();
                let stars = (0..26)
                    .map(|_| {
                        (
                            self.r.below(W) as i32,
                            self.r.below((L1 - 1) as usize) as i32,
                            self.r.f(),
                            self.uniform(0.5, 2.0),
                        )
                    })
                    .collect();
                let moon = (
                    self.uniform(4.0, 33.0),
                    if self.r.chance(0.5) { 1.2 } else { 6.0 },
                    self.uniform(2.4, 3.4),
                );
                Inner::Mirror {
                    swells,
                    rings: Vec::new(),
                    next: 0.0,
                    stars,
                    moon,
                    meteor: None,
                    when: self.uniform(3.0, 8.0),
                }
            }
            Under::Circuit => {
                let mut traces = Vec::new();
                for _ in 0..MAX_TRACES {
                    let born = self.uniform(-7.0, -1.0);
                    if let Some(t) = self.route(&traces, born) {
                        traces.push(t);
                    }
                }
                Inner::Circuit { traces, next: 0.0 }
            }
            Under::Glitch => Inner::Glitch {
                bands: Vec::new(),
                blocks: Vec::new(),
                next: 0.0,
                power: 0.0,
                split: 1,
                held: 0.0,
            },
            Under::Stardust => {
                let pals = [
                    [Ink::Hot, Ink::Accent, Ink::Dust, Ink::Glitter],
                    [Ink::Hot, Ink::Accent, Ink::DustIce, Ink::Glitter],
                    [Ink::Hot, Ink::Accent, Ink::Mag, Ink::DustRose],
                ];
                Inner::Stardust {
                    p: Vec::new(),
                    g: self.uniform(1.2, 3.2),
                    turn: if self.r.chance(0.5) { -1.0 } else { 1.0 },
                    pal: self.pick(&pals).unwrap_or(pals[0]),
                }
            }
            Under::Horizon => {
                let amp = self.uniform(2.5, 4.5);
                let far = self.ridge(amp, 0.62);
                let amp = self.uniform(1.4, 2.6);
                let near = self.ridge(amp, 0.5);
                let sun = self.uniform(6.0, 31.0);
                let sr = self.uniform(6.5, 9.5);
                let city = self.r.chance(0.45);
                let v = self.uniform(1.0, 1.9);
                let b = (0..W / 2 + 2)
                    .map(|_| {
                        if self.r.chance(0.7) {
                            self.r.below(5) as i32
                        } else {
                            3 + self.r.below(4) as i32
                        }
                    })
                    .collect();
                let stars = (0..30)
                    .map(|_| {
                        (
                            self.r.below(W) as i32,
                            self.r.below((L1 - 2) as usize) as i32,
                            self.r.f(),
                        )
                    })
                    .collect();
                let pals = [
                    (Ink::Mag, Ink::Accent),
                    (Ink::Dusk0, Ink::Dusk1),
                    (Ink::Dusk2, Ink::Mag),
                ];
                Inner::Horizon {
                    far,
                    near,
                    sun,
                    sr,
                    city,
                    v,
                    b,
                    stars,
                    pal: self.pick(&pals).unwrap_or(pals[0]),
                    shot: None,
                    when: self.uniform(2.0, 6.0),
                    bump: self.uniform(0.6, 1.5),
                    ice: self.r.chance(0.5),
                }
            }
            Under::Tesla => Inner::Tesla {
                arcs: Vec::new(),
                next: 0.0,
                sparks: Vec::new(),
                c: self
                    .pick(&[Ink::Charge0, Ink::Charge1, Ink::Charge2])
                    .unwrap_or(Ink::Charge0),
            },
            Under::Scope => {
                let second = self
                    .pick(&[Ink::Vio, Ink::Cyan, Ink::Green, Ink::Mag])
                    .unwrap_or(Ink::Vio);
                let third = self
                    .pick(&[Ink::Vio, Ink::Cyan, Ink::Mag])
                    .unwrap_or(Ink::Cyan);
                let ch = [
                    (15.6, 3.1, Ink::Accent),
                    (15.6, 2.3, second),
                    (9.5, 7.5, third),
                ]
                .into_iter()
                .map(|(y, a, c)| Channel {
                    f: [0; 3].map(|_| {
                        (
                            self.uniform(0.12, 0.75),
                            self.uniform(-7.0, 7.0),
                            self.uniform(0.3, 1.0),
                        )
                    }),
                    y,
                    a,
                    c,
                    kind: self.r.below(4),
                })
                .collect();
                Inner::Scope {
                    ch,
                    old: vec![None; W * H],
                    next: self.uniform(4.0, 8.0),
                    beat: self.uniform(0.7, 1.4),
                }
            }
        };
    }

    /// A ridge line by midpoint displacement, scaled to 0..`amp`.
    fn ridge(&mut self, amp: f32, rough: f32) -> Vec<f32> {
        let mut p = vec![self.uniform(0.2, 1.0), self.uniform(0.2, 1.0)];
        let mut a = 0.8;
        while p.len() < 70 {
            let mut next = Vec::with_capacity(p.len() * 2);
            for pair in p.windows(2) {
                next.push(pair[0]);
                next.push((pair[0] + pair[1]) / 2.0 + self.uniform(-a, a) * 0.5);
            }
            if let Some(last) = p.last() {
                next.push(*last);
            }
            p = next;
            a *= rough;
        }
        let lo = p.iter().copied().fold(f32::MAX, f32::min);
        let hi = p.iter().copied().fold(f32::MIN, f32::max);
        let d = (hi - lo).max(1e-3);
        p.into_iter().map(|q| (q - lo) / d * amp).collect()
    }

    /// A new trace that finds its own free way, or `None`.
    fn route(&mut self, traces: &[Trace], born: f32) -> Option<Trace> {
        let mut used = vec![false; W * H];
        for t in traces {
            for (x, y) in &t.p {
                for dx in -1..=1 {
                    if (0..WI).contains(&(x + dx)) && (0..HI).contains(y) {
                        used[*y as usize * W + (x + dx) as usize] = true;
                    }
                }
            }
        }
        let inside = |x: i32, y: i32| (0..WI).contains(&x) && (0..HI).contains(&y);
        for _ in 0..30 {
            let k = self.r.f();
            let (mut x, mut y, mut d) = if k < 0.55 {
                let (x, y) = self.edge(1);
                (x, y + 1, (0, 1))
            } else if k < 0.72 {
                let (x, y) = self.edge(-1);
                (x, y - 1, (0, -1))
            } else {
                match self.r.below(3) {
                    0 => (0, self.r.below(H) as i32, (1, 0)),
                    1 => (WI - 1, self.r.below(H) as i32, (-1, 0)),
                    _ => (self.r.below(W) as i32, HI - 1, (0, -1)),
                }
            };
            let blocked = |x: i32, y: i32, p: &[(i32, i32)], me: &Self| {
                !inside(x, y)
                    || used[y as usize * W + x as usize]
                    || me.is_letter(x, y)
                    || p.contains(&(x, y))
            };
            if blocked(x, y, &[], self) {
                continue;
            }
            let mut p = vec![(x, y)];
            let want = 6 + self.r.below(18);
            while p.len() < want {
                let (mut nx, mut ny) = (x + d.0, y + d.1);
                if blocked(nx, ny, &p, self) || self.r.chance(0.17) {
                    d = if self.r.chance(0.5) {
                        (d.1, d.0)
                    } else {
                        (-d.1, -d.0)
                    };
                    (nx, ny) = (x + d.0, y + d.1);
                    if blocked(nx, ny, &p, self) {
                        break;
                    }
                }
                (x, y) = (nx, ny);
                p.push((x, y));
            }
            if p.len() >= 4 {
                return Some(Trace {
                    p,
                    born,
                    life: self.uniform(7.0, 15.0),
                    v: self.uniform(12.0, 26.0),
                    c: self
                        .pick(&[Ink::Cyan, Ink::Green, Ink::Vio, Ink::Mag])
                        .unwrap_or(Ink::Cyan),
                    sig: Vec::new(),
                    next: born + 1.0 + self.r.f() * 2.0,
                    hit: 0.0,
                });
            }
        }
        None
    }

    /// A bolt from `a` to `b` by midpoint displacement, perhaps forked.
    fn bolt(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        mut amp: f32,
        fork: bool,
    ) -> Vec<(Vec<(f32, f32)>, f32)> {
        let mut p = vec![a, b];
        while amp > 0.5 {
            let mut next = Vec::with_capacity(p.len() * 2);
            for pair in p.windows(2) {
                let (u, v) = (pair[0], pair[1]);
                next.push(u);
                next.push((
                    (u.0 + v.0) / 2.0 + self.uniform(-amp, amp),
                    (u.1 + v.1) / 2.0 + self.uniform(-amp, amp) * 0.5,
                ));
            }
            next.push(b);
            p = next;
            amp *= 0.55;
        }
        let mut out = Vec::new();
        if fork && p.len() > 5 {
            let i = 2 + self.r.below(p.len() - 4);
            if let Some(&from) = p.get(i) {
                let to = (
                    from.0 + self.uniform(-8.0, 8.0),
                    from.1 + self.uniform(2.0, 6.0),
                );
                for (q, _) in self.bolt(from, to, 1.6, false) {
                    out.push((q, 0.5));
                }
            }
        }
        out.insert(0, (p, 1.0));
        out
    }

    /// Advances the effect by one [`STEP`].
    pub fn step(&mut self) {
        self.t += STEP;
        let t = self.t;
        // The inner state is taken out so the helpers can borrow `self`.
        let mut inner = std::mem::replace(
            &mut self.inner,
            Inner::Circuit {
                traces: Vec::new(),
                next: 0.0,
            },
        );
        match &mut inner {
            Inner::Mirror {
                rings,
                next,
                meteor,
                when,
                ..
            } => {
                rings.retain(|r| r.2 < 1.6);
                for r in rings.iter_mut() {
                    r.2 += STEP;
                }
                if t > *next {
                    if rings.len() < MAX_RINGS {
                        rings.push((
                            self.uniform(2.0, 35.0),
                            self.uniform(L1 as f32 + 1.0, H as f32 - 1.0),
                            0.0,
                        ));
                    }
                    *next = t + self.expo(1.5);
                }
                if t > *when {
                    *meteor = Some((t, self.uniform(0.0, 26.0), self.uniform(16.0, 28.0)));
                    *when = t + self.uniform(6.0, 14.0);
                }
            }
            Inner::Circuit { traces, next } => {
                for a in traces.iter_mut() {
                    if t > a.next {
                        if a.sig.len() < MAX_SIGNALS {
                            a.sig.push(0.0);
                        }
                        a.next = t + self.expo(0.55) + 0.25;
                    }
                    let end = a.p.len() as f32 - 1.0;
                    for q in &mut a.sig {
                        *q += a.v * STEP;
                    }
                    a.hit *= 0.93;
                    if a.sig.iter().any(|q| *q >= end) {
                        a.hit = 1.0;
                        a.sig.retain(|q| *q < end);
                    }
                }
                traces.retain(|a| t - a.born < a.life + 1.2);
                if traces.len() < MAX_TRACES && t > *next {
                    if let Some(tr) = self.route(traces, t) {
                        traces.push(tr);
                    }
                    *next = t + 0.25;
                }
            }
            Inner::Glitch {
                bands,
                blocks,
                next,
                power,
                split,
                held,
            } => {
                *power = (self.n(t * 0.5, 3.0) * 2.4 - 1.0).clamp(0.0, 1.0);
                let want = 1 + (2.4 * *power * self.n(t * 3.0, 9.0)) as i32;
                if want != *split && t - *held >= SPLIT_HOLD {
                    *split = want;
                    *held = t;
                }
                bands.retain(|b| b.3 > 0.0);
                blocks.retain(|b| b.3 > 0.0);
                for b in bands.iter_mut() {
                    b.3 -= STEP;
                }
                for b in blocks.iter_mut() {
                    b.3 -= STEP;
                }
                if t > *next {
                    *next = t + self.expo(2.5 + 16.0 * *power);
                    if bands.len() < MAX_BANDS {
                        bands.push((
                            self.r.below(H + 1) as i32 - 1,
                            1 + self.r.below(3) as i32,
                            self.gauss(2.0 + 7.0 * *power) as i32,
                            self.uniform(0.12, 0.55),
                            self.r.below(10) as i32,
                        ));
                    }
                    if self.r.chance(0.3 + 0.5 * *power) && blocks.len() < MAX_BANDS {
                        blocks.push((
                            self.r.below(W) as i32,
                            self.r.below(H) as i32,
                            2 + self.r.below(7) as i32,
                            self.uniform(0.08, 0.3),
                            self.pick(&[Ink::Cyan, Ink::Mag, Ink::Hot, Ink::Vio])
                                .unwrap_or(Ink::Cyan),
                        ));
                    }
                }
            }
            Inner::Stardust { p, g, turn, .. } => {
                let more = p.len() < MAX_DUST - 2 && self.r.chance(0.75 + 0.25 * t.sin());
                for _ in 0..if more { 2 } else { 0 } {
                    let up = self.r.chance(0.3);
                    let (x, y) = self.edge(if up { -1 } else { 1 });
                    p.push([
                        x as f32 + self.r.f(),
                        y as f32 + if up { -0.5 } else { 1.2 },
                        self.uniform(-1.0, 1.0),
                        if up {
                            -self.uniform(1.0, 3.0)
                        } else {
                            self.uniform(0.5, 2.0)
                        },
                        0.0,
                        self.uniform(2.5, 6.5),
                        self.r.below(4) as f32,
                        self.r.f() * TAU,
                    ]);
                }
                let e = 0.35;
                let f = |x: f32, y: f32| self.n(x * 0.11, y * 0.13 + t * 0.18);
                for q in p.iter_mut() {
                    let wx = (f(q[0], q[1] + e) - f(q[0], q[1] - e)) / e;
                    let wy = -(f(q[0] + e, q[1]) - f(q[0] - e, q[1])) / e;
                    let lift = if q[1] > L0 as f32 { 1.0 } else { -0.4 };
                    q[2] += (wx * 130.0 * *turn - q[2]) * STEP * 2.2;
                    q[3] += (wy * 70.0 + *g * lift - q[3]) * STEP * 2.0;
                    q[0] += q[2] * STEP;
                    q[1] += q[3] * STEP;
                    q[4] += STEP;
                }
                p.retain(|q| {
                    q[4] < q[5]
                        && (-1.0..=W as f32).contains(&q[0])
                        && (-1.0..=H as f32).contains(&q[1])
                });
            }
            Inner::Horizon { shot, when, .. } => {
                if t > *when {
                    *shot = Some((
                        t,
                        self.uniform(-4.0, 24.0),
                        self.uniform(0.0, 3.0),
                        self.uniform(18.0, 30.0),
                    ));
                    *when = t + self.uniform(4.0, 11.0);
                }
            }
            Inner::Tesla {
                arcs, next, sparks, ..
            } => {
                let load = self.n(t * 0.7, 1.0);
                arcs.retain(|a| a.1 > 0.0);
                for a in arcs.iter_mut() {
                    a.1 -= STEP;
                }
                for q in sparks.iter_mut() {
                    q[0] += q[2] * STEP;
                    q[1] += q[3] * STEP;
                    q[3] += 26.0 * STEP;
                    q[4] -= STEP;
                }
                sparks.retain(|q| q[4] > 0.0);
                if t > *next {
                    *next = t + 0.10 + self.expo(3.5 + 9.0 * load);
                    let k = self.r.f();
                    let (a, b) = if k < 0.55 {
                        let a = self.edge(1);
                        let x = (a.0 as f32 + self.gauss(7.0)).clamp(0.0, 36.0);
                        ((a.0 as f32, a.1 as f32), (x, H as f32 - 1.0))
                    } else if k < 0.75 {
                        let a = self.edge(-1);
                        let x = (a.0 as f32 + self.gauss(9.0)).clamp(0.0, 36.0);
                        ((a.0 as f32, a.1 as f32), (x, 0.0))
                    } else if k < 0.9 {
                        let y = self.uniform(1.0, 18.0);
                        let left = self.r.chance(0.5);
                        let score = |q: &(i32, i32)| {
                            let d = (q.1 as f32 - y).abs();
                            if left {
                                q.0 as f32 * 3.0 + d
                            } else {
                                -(q.0 as f32 * 3.0 - d)
                            }
                        };
                        let near = self
                            .letters
                            .iter()
                            .min_by(|p, q| score(p).total_cmp(&score(q)))
                            .copied()
                            .unwrap_or((18, 6));
                        (
                            (if left { 0.0 } else { 36.0 }, y),
                            (near.0 as f32, near.1 as f32),
                        )
                    } else {
                        (
                            (self.uniform(0.0, 8.0), self.uniform(14.0, 18.0)),
                            (self.uniform(28.0, 36.0), self.uniform(14.0, 18.0)),
                        )
                    };
                    let m = self.uniform(0.35, 0.7);
                    if arcs.len() < MAX_ARCS {
                        let lines = self.bolt(a, b, 3.6, true);
                        arcs.push((lines, m, m, b));
                    }
                    for _ in 0..2 + self.r.below(5) {
                        if sparks.len() < MAX_SPARKS {
                            sparks.push([
                                b.0,
                                b.1,
                                self.uniform(-14.0, 14.0),
                                -self.uniform(4.0, 15.0),
                                self.uniform(0.2, 0.6),
                            ]);
                        }
                    }
                }
            }
            Inner::Scope {
                ch,
                old,
                next,
                beat,
            } => {
                for o in old.iter_mut() {
                    *o = o.and_then(|(c, k)| (k > 0.06).then_some((c, k * 0.80)));
                }
                for (i, c) in ch.iter().enumerate() {
                    let (lo, hi) = if i == 2 { (0, L1 + 1) } else { (L1, HI - 1) };
                    let k = [1.0, 0.6, 0.34][i.min(2)];
                    for x in 0..WI {
                        let a = self.signal(c, x as f32, t, *beat);
                        let b = self.signal(c, x as f32 + 1.0, t, *beat);
                        let (from, to) = (a.min(b) as i32, a.max(b) as i32);
                        for y in from.max(-1)..=to.min(HI) {
                            let y = y.clamp(lo, hi);
                            if let Some(slot) = old.get_mut(y as usize * W + x as usize) {
                                if slot.is_none_or(|(_, was)| was <= k) {
                                    *slot = Some((c.c, k));
                                }
                            }
                        }
                    }
                }
                if t > *next {
                    let i = self.r.below(ch.len());
                    let kind = self.r.below(4);
                    let j = self.r.below(3);
                    let (f, a) = (self.uniform(0.12, 0.75), self.uniform(0.3, 1.0));
                    if let Some(c) = ch.get_mut(i) {
                        c.kind = kind;
                        c.f[j] = (f, c.f[j].1, a);
                    }
                    *next = t + self.uniform(3.0, 7.0);
                }
            }
        }
        self.inner = inner;
    }

    /// One channel's height at `x`.
    fn signal(&self, c: &Channel, x: f32, t: f32, beat: f32) -> f32 {
        let mut v =
            c.f.iter()
                .map(|(f, w, a)| a * (x * f + t * w).sin())
                .sum::<f32>()
                / 1.9
                * (0.35 + self.n(t * 0.5, c.y + c.kind as f32));
        match c.kind {
            // A pulse runs through.
            1 => {
                let q = ((x - t * 13.0).rem_euclid(24.0) - 12.0) / 1.1;
                v += 1.5 * (-q * q).exp() * (x * 2.2).sin();
            }
            // Cut off, almost square.
            2 => v = (v * 3.0).clamp(-1.0, 1.0) * 0.62,
            // Noise.
            3 => v += (self.n(x * 1.7, t * 9.0) - 0.5) * 1.1,
            _ => {}
        }
        c.y - v * c.a * (0.8 + 0.2 * (t * TAU * beat).sin())
    }

    /// The field as it is now.
    pub fn draw(&self, kit: &Kit) -> Field {
        let mut o = Field::new();
        let (bg, t) = (kit.bg, self.t);
        let body = body(kit);
        let (accent, hot) = (kit.c(Ink::Accent), kit.c(Ink::Hot));
        match &self.inner {
            Inner::Mirror {
                swells,
                rings,
                stars,
                moon,
                meteor,
                ..
            } => {
                let (mx, my, mr) = ((moon.0 + t * 0.05).rem_euclid(37.0), moon.1, moon.2);
                let glow = kit.c(Ink::MoonGlow);
                for (x, y, q, f) in stars {
                    let a = (0.12 + 0.38 * q) * (0.6 + 0.4 * (t * f + q * 9.0).sin());
                    o.set(*x, *y, bg.mix(kit.c(Ink::Star), a));
                }
                let on_moon = |x: i32, y: i32| (x as f32 - mx).hypot(y as f32 - my) < mr;
                for y in 0..L1 {
                    for x in 0..WI {
                        if on_moon(x, y) {
                            o.set(x, y, bg.mix(glow, 0.42));
                        }
                    }
                }
                if let Some((at, x0, v)) = meteor {
                    let a = t - at;
                    for i in 0..9 {
                        let d = a * v - i as f32;
                        let (x, y) = (x0 + d, d * 0.28);
                        if (0.0..L1 as f32).contains(&y) && a < 1.4 && d >= 0.0 {
                            o.set(x as i32, y as i32, hot.mix(bg, i as f32 / 9.0));
                        }
                    }
                }
                for y in L1..HI {
                    let d = (y - L1) as f32;
                    for x in 0..WI {
                        let xf = x as f32;
                        let mut e: f32 = swells
                            .iter()
                            .map(|(f, v, p, a)| a * (xf * f + d * 1.7 + t * v + p).sin())
                            .sum::<f32>()
                            * (0.16 + d * 0.10);
                        for (rx, ry, a) in rings {
                            let q = (xf - rx).hypot((y as f32 - ry) * 2.1) - a * 9.0;
                            e += 2.2 * (-q * q).exp() * (1.0 - a / 1.6);
                        }
                        let (sx, sy) = ((xf + e).round() as i32, L1 - 1 - (d * 1.25) as i32);
                        let mut base = bg.mix(kit.c(Ink::Water), 0.30 + 0.05 * d);
                        if let Some(c) = letter(&body, sx - 3, sy - L0) {
                            let c = c.mix(kit.c(Ink::WaterTint), 0.18 + d * 0.05);
                            base = base.mix(c, 0.78 - d * 0.07);
                        } else if on_moon(sx, sy) {
                            base = base.mix(glow, 0.4);
                        }
                        o.set(x, y, base.mix(kit.peak, (e.abs() - 1.7).max(0.0) * 0.16));
                    }
                }
            }
            Inner::Circuit { traces, .. } => {
                for a in traces {
                    let age = t - a.born;
                    let len = a.p.len();
                    let n = len as f32 * (age / 0.9).clamp(0.0, 1.0);
                    let k = ((a.life + 1.2 - age) / 1.2).clamp(0.0, 1.0);
                    for (x, y) in a.p.iter().take(n as usize) {
                        let s = if *y >= L1 { 0.30 } else { 0.20 };
                        o.set(*x, *y, bg.mix(accent, s * k));
                    }
                    if n >= len as f32 {
                        for q in &a.sig {
                            for i in 0..6usize {
                                let Some((x, y)) =
                                    (*q as usize).checked_sub(i).and_then(|j| a.p.get(j))
                                else {
                                    continue;
                                };
                                let head = if i == 0 { hot } else { accent };
                                o.over(*x, *y, bg, head, 1.0 - i as f32 / 6.0);
                            }
                        }
                        if let Some((x, y)) = a.p.last() {
                            for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                                let s = if dx == 0 && dy == 0 {
                                    1.0
                                } else {
                                    0.5 * a.hit + 0.12
                                };
                                o.over(
                                    x + dx,
                                    y + dy,
                                    bg,
                                    kit.c(a.c),
                                    (0.35 + 0.65 * a.hit) * k * s,
                                );
                            }
                        }
                    }
                }
            }
            Inner::Glitch {
                bands,
                blocks,
                power,
                split,
                ..
            } => {
                let split = *split;
                let (cyan, mag) = (kit.c(Ink::Cyan), kit.c(Ink::Mag));
                // Ghosts of the letters: above, behind and below.
                for y in 0..HI {
                    let below = y >= L1;
                    let m = if below {
                        9 - ((y - L1) as f32 * 1.25) as i32
                    } else {
                        y - L0
                    };
                    let a = if below {
                        0.60 - 0.05 * (y - L1) as f32
                    } else {
                        0.10 + 0.45 * power
                    };
                    let w = if below {
                        ((self.n(y as f32 * 0.9, t * 1.7) - 0.5) * (3.0 + 9.0 * power)) as i32
                    } else {
                        0
                    };
                    for x in 0..WI {
                        for (dx, c) in [(-split, cyan), (split, mag)] {
                            if solid(x - 3 + dx + w, m) {
                                o.over(x, y, bg, c, a);
                            }
                        }
                        if below && solid(x - 3 + w, m) {
                            o.over(x, y, bg, accent, a);
                        }
                    }
                }
                let snow = bg.mix(kit.peak, 0.22);
                for (y0, hh, dx, a, src) in bands {
                    for y in (*y0).max(0)..(y0 + hh).min(HI) {
                        for x in 0..WI {
                            let row = (src + y - y0).rem_euclid(10);
                            if let Some(c) = letter(&body, x - 3 + dx, row) {
                                let tint = [cyan, mag, c][(src + y0).rem_euclid(3) as usize];
                                o.over(x, y, bg, c.mix(tint, 0.75), (a * 4.0).min(0.85));
                            } else if hash(x / 2 + (t * 20.0) as i32, y + self.k as i32) > 0.90 {
                                o.set(x, y, snow);
                            }
                        }
                    }
                }
                for (x0, y, w, a, c) in blocks {
                    for x in *x0..(x0 + w).min(WI) {
                        o.over(x, *y, bg, kit.c(*c), (a * 7.0).min(0.9));
                    }
                }
                let roll = (t * 9.0) as i32 % (HI + 14);
                for x in 0..WI {
                    o.over(x, roll, bg, kit.peak, 0.10);
                }
            }
            Inner::Stardust { p, pal, .. } => {
                for q in p {
                    let (x, y, vx, vy, a, life) = (q[0], q[1], q[2], q[3], q[4], q[5]);
                    let k = (a * 5.0).min(1.0) * (1.0 - a / life).max(0.0).powf(0.4);
                    let tw = 0.55 + 0.45 * (t * 5.0 + q[7]).sin();
                    let c = kit.c(pal[(q[6] as usize).min(3)]);
                    o.over(
                        (x - vx * 0.09) as i32,
                        (y - vy * 0.09) as i32,
                        bg,
                        c,
                        0.28 * k,
                    );
                    o.over(
                        x as i32,
                        y as i32,
                        bg,
                        c.mix(kit.peak, 0.4 * tw),
                        k * (0.45 + 0.55 * tw),
                    );
                    if tw > 0.985 && k > 0.5 {
                        o.glow(x, y, bg, c, k, 1);
                    }
                }
            }
            Inner::Horizon {
                far,
                near,
                sun,
                sr,
                city,
                v,
                b,
                stars,
                pal,
                shot,
                bump,
                ice,
                ..
            } => {
                let (suns, pink) = kit.sun(*ice);
                // A pink sun over the magenta ground would blend in.
                let pal = if pink && pal.0 == Ink::Mag {
                    (Ink::Dusk0, Ink::Dusk1)
                } else {
                    *pal
                };
                let (c0, c1) = (kit.c(pal.0), kit.c(pal.1));
                let sy = L1 as f32 - 1.5;
                for (x, y, q) in stars {
                    let a = (0.10 + 0.35 * q) * (0.65 + 0.35 * (t * 1.7 + q * 20.0).sin());
                    o.set(*x, *y, bg.mix(kit.peak, a));
                }
                for y in 0..L1 {
                    let yf = y as f32;
                    for x in 0..WI {
                        let slit = yf > sy - 4.0 && (yf + t * 0.8) as i32 % 3 == 0;
                        if (x as f32 - sun).hypot(yf - sy) < *sr && !slit {
                            let c = ramp(&suns, (yf - sy + sr) / sr);
                            o.set(x, y, bg.mix(c, 0.58));
                        }
                    }
                }
                if let Some((at, x0, y0, speed)) = shot {
                    let a = t - at;
                    for i in 0..8 {
                        let d = a * speed - i as f32;
                        if d > 0.0 && a < 1.3 && y0 + d * 0.3 < L1 as f32 - 2.0 {
                            o.set(
                                (x0 + d) as i32,
                                (y0 + d * 0.3) as i32,
                                hot.mix(bg, i as f32 / 8.0),
                            );
                        }
                    }
                }
                for x in 0..WI {
                    let ux = x as usize;
                    let ridge = far.get(ux).copied().unwrap_or(0.0) as i32;
                    for y in (L1 - 1 - ridge)..L1 {
                        o.set(x, y, bg.mix(c0, 0.22));
                    }
                    let top = if *city {
                        b.get(ux / 2).copied().unwrap_or(0)
                    } else {
                        near.get(ux + 20).copied().unwrap_or(0.0) as i32
                    };
                    for y in (L1 - top)..L1 {
                        let window = *city
                            && hash(x + self.k as i32, y) > 0.72
                            && hash(x, y + (t * 0.4 + hash(x, y) * 9.0) as i32) > 0.3;
                        o.set(
                            x,
                            y,
                            if window {
                                bg.mix(kit.c(Ink::Window), 0.5)
                            } else {
                                bg.mix(c0, 0.36)
                            },
                        );
                    }
                }
                let depth = (HI - L1) as f32;
                for y in L1..HI {
                    let n = ((y - L1) as f32 + 0.2) / depth;
                    let c = c0.mix(c1, n);
                    let bend = (t * 0.23 + self.k).sin() * 6.0 * (1.0 - n);
                    let k = 2.6 / (n + 0.2) + t * v;
                    let k2 = 2.6 / (n + 0.125 + 0.2) + t * v;
                    let line = bg.mix(c, 0.34 + 0.5 * n);
                    for x in 0..WI {
                        let hill = self.n(x as f32 * 0.16, k.floor() * 1.7) * bump;
                        let a = if y == L1 {
                            0.95
                        } else if k.floor() != k2.floor() {
                            0.34 + 0.5 * n
                        } else {
                            0.06 + 0.10 * hill
                        };
                        o.set(x, y, bg.mix(c, a));
                    }
                    if y > L1 {
                        for i in -11..=11 {
                            let i = i as f32;
                            let a = 18.0 + bend + i * 2.3 * (1.0 + 2.6 * n);
                            let b = 18.0 + bend * 0.8 + i * 2.3 * (1.0 + 2.6 * (n + 0.125));
                            let lo = a.min(b) as i32;
                            for x in lo..(a.max(b) as i32).max(lo + 1) {
                                o.set(x, y, line);
                            }
                        }
                    }
                }
            }
            Inner::Tesla {
                arcs, sparks, c, ..
            } => {
                let c = kit.c(*c);
                // The ground hums.
                for x in 0..WI {
                    let g = self.n(x as f32 * 0.22, t * 0.9);
                    o.set(x, HI - 1, bg.mix(c, 0.14 + 0.30 * g));
                    o.set(x, HI - 2, bg.mix(c, 0.16 * g));
                }
                // Charge creeps along the edges of the letters.
                for (x, y) in &self.letters {
                    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        let (qx, qy) = (x + dx, y + dy);
                        if !self.is_letter(qx, qy) {
                            let g = self.n(qx as f32 * 0.35 + t * 1.3, qy as f32 * 0.35 - t * 0.7)
                                - 0.52;
                            o.set(qx, qy, bg.mix(c.mix(kit.peak, g * 1.6), g.max(0.0) * 2.6));
                        }
                    }
                }
                for (lines, a, m, end) in arcs {
                    let k = (a / m).max(0.0).powf(0.8);
                    for (p, w) in lines {
                        let main = *w >= 1.0;
                        for pair in p.windows(2) {
                            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
                            let n = ((ax - bx).abs().max((ay - by).abs()) * 2.0) as i32 + 1;
                            for j in 0..=n {
                                let u = j as f32 / n as f32;
                                let (x, y) =
                                    ((ax + (bx - ax) * u) as i32, (ay + (by - ay) * u) as i32);
                                o.over(x, y, bg, if main { kit.peak } else { c }, k * w);
                                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                                    if main || !o.has(x + dx, y + dy) {
                                        o.over(x + dx, y + dy, bg, c, 0.13 * k * w);
                                    }
                                }
                            }
                        }
                    }
                    o.glow(end.0, end.1, bg, kit.peak, k * 0.8, 2);
                }
                for q in sparks {
                    o.over(q[0] as i32, q[1] as i32, bg, hot, (q[4] * 3.0).min(1.0));
                }
            }
            Inner::Scope { old, .. } => {
                let dot = bg.mix(kit.peak, 0.085);
                for x in (0..WI).step_by(4) {
                    for y in [1, 4, 7, 10, 13, 16, 19] {
                        o.set(x, y, dot);
                    }
                }
                for x in 0..WI {
                    o.unless_set(x, 16, bg.mix(kit.peak, 0.05));
                }
                for (i, slot) in old.iter().enumerate() {
                    let Some((ink, k)) = slot else { continue };
                    let (x, y) = ((i % W) as i32, (i / W) as i32);
                    let c = kit.c(*ink);
                    o.over(x, y, bg, c.mix(hot, 0.45 * (k - 0.7).max(0.0) / 0.3), *k);
                    if *k > 0.5 {
                        o.unless_set(x, y - 1, bg.mix(c, 0.16 * k));
                        o.unless_set(x, y + 1, bg.mix(c, 0.16 * k));
                    }
                }
            }
        }
        o.yield_to_letters(kit, &body);
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    fn kit() -> Kit {
        Kit::new(&Theme::dark())
    }

    fn after(kind: Under, seed: u64, steps: usize) -> Field {
        let mut fx = Fx::new(kind, seed);
        for _ in 0..steps {
            fx.step();
        }
        fx.draw(&kit())
    }

    #[test]
    fn the_same_seed_gives_the_same_picture_and_another_seed_another() {
        for u in Under::ALL {
            assert_eq!(after(u, 7, 200), after(u, 7, 200), "{u:?}");
            assert_ne!(after(u, 7, 200), after(u, 8, 200), "{u:?}");
            assert_eq!(Under::numbered(u.number()), Some(u));
        }
    }

    /// Every half cell behind a letter or beside one differs from that
    /// letter's lightness by at least [`MIN_CONTRAST`].
    fn letters_win(kit: &Kit, f: &Field, what: &str) {
        let body = body(kit);
        for ly in 0..(art::BODY * 2) as i32 {
            for lx in 0..art::W as i32 {
                let Some(l) = letter(&body, lx, ly) else {
                    continue;
                };
                let row = ly / 2;
                for dx in -1..=1 {
                    for half in (row - 1) * 2..(row + 2) * 2 {
                        let (x, y) = (lx + dx + 3, half + L0);
                        if x < 0 || y < 0 {
                            continue;
                        }
                        let behind = f.at(x as usize, y as usize).unwrap_or(kit.bg);
                        let d = (behind.light() - l.light()).abs();
                        assert!(
                            d >= MIN_CONTRAST - 1e-4,
                            "{what}: contrast {d} at letter ({lx},{ly}), field ({x},{y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fifty_seeds_run_a_minute_each_and_stay_bounded() {
        let kit = kit();
        for u in Under::ALL {
            for seed in 0..50 {
                let mut fx = Fx::new(u, seed);
                for step in 0..(60.0 / STEP) as usize {
                    fx.step();
                    assert!(
                        fx.load() <= MAX_DUST + MAX_TRACES * (MAX_SIGNALS + 1),
                        "{u:?} seed {seed}: {} things",
                        fx.load()
                    );
                    if step % 97 == 96 {
                        let f = fx.draw(&kit);
                        assert!(f.0.iter().any(Option::is_some), "{u:?} is empty");
                        letters_win(&kit, &f, &format!("{u:?} seed {seed} step {step}"));
                    }
                }
            }
        }
    }

    /// F12: no large part of the sign changes brightness strongly more
    /// than three times a second (photosensitivity). Measured over the
    /// whole field: a frame counts as a flash when a fifth of the field
    /// changes its lightness by more than 0.2 from the frame before.
    #[test]
    fn no_effect_flashes_more_than_three_times_a_second() {
        let kit = kit();
        for u in Under::ALL {
            for seed in 0..12 {
                let mut fx = Fx::new(u, seed);
                let mut last = fx.draw(&kit);
                let mut flashes: Vec<usize> = Vec::new();
                for step in 0..(30.0 / STEP) as usize {
                    fx.step();
                    let now = fx.draw(&kit);
                    let light = |c: &Option<C>| c.unwrap_or(kit.bg).light();
                    let changed = now
                        .0
                        .iter()
                        .zip(&last.0)
                        .filter(|(a, b)| (light(a) - light(b)).abs() > 0.2)
                        .count();
                    if changed * 5 > W * H {
                        flashes.push(step);
                    }
                    last = now;
                }
                let second = (1.0 / STEP) as usize;
                for (i, at) in flashes.iter().enumerate() {
                    let within = flashes[i..].iter().filter(|s| **s < at + second).count();
                    assert!(
                        within <= 3,
                        "{u:?} seed {seed}: {within} flashes in a second"
                    );
                }
            }
        }
    }

    #[test]
    fn a_round_shows_each_effect_once() {
        assert!(Under::ALL.contains(&choose(None, 1)));
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("start-sign.state");
        let mut seen: Vec<Under> = (0..7).map(|i| choose(Some(&state), i)).collect();
        seen.sort_by_key(|u| u.number());
        assert_eq!(seen, Under::ALL);
        // A broken file is a new round.
        std::fs::write(&state, "junk 99").unwrap();
        let next = choose(Some(&state), 3);
        assert!(Under::ALL.contains(&next));
        let left = std::fs::read_to_string(&state).unwrap();
        assert_eq!(left.split(' ').count(), 6);
    }
}
