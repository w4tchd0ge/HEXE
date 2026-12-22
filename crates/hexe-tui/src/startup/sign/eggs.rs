//! The six easter eggs. An egg never moves a grain itself: each step it
//! rewrites the grains' [`Aim`]s (targets, springs, forces, colours), and
//! the sign's simulation moves them. What is not a grain (a moon, a
//! witch, stars, sparks) is a prop, drawn at the strength of the sign's
//! `Egg` value, so it fades instead of popping when an egg is cut short.
//!
//! - **Broom**: a witch sweeps the grains off and conjures them back.
//! - **Bats**: the grains fly as bats in front of a rising moon.
//! - **Black hole**: it pulls the grains into its disc and throws them out.
//! - **Alchemy**: the grains become gold, goo, oil and brew in a small
//!   falling-sand world (the idea only; own rules, own pixels).
//! - **Life**: Conway's Game of Life borrows the grains, forwards and back.
//! - **Hexdump**: the grains become hex digits, rain down and are decoded.
//!
//! Coordinates are the sign's own: x in cells, y in half cells, from the
//! risen sign's top left.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

use super::paint::Picture;
use super::{clamp01, ease, hash, span, Aim, Geom, Grain, Rng, Sign, Val, DT, V};
use crate::theme::sign::{ramp, Ink, Kit, C};

/// An easter egg.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EggKind {
    /// The letters become materials and fall.
    Alchemy,
    /// A black hole.
    Hole,
    /// Bats and a moon.
    Bats,
    /// Conway's Game of Life.
    Life,
    /// A hexdump.
    Dump,
    /// A witch on a broom.
    Broom,
}

impl EggKind {
    /// All six.
    pub const ALL: [EggKind; 6] = [
        EggKind::Alchemy,
        EggKind::Hole,
        EggKind::Bats,
        EggKind::Life,
        EggKind::Dump,
        EggKind::Broom,
    ];

    /// Its name (GIF files).
    #[cfg(test)]
    pub fn name(self) -> &'static str {
        match self {
            EggKind::Alchemy => "alchemy",
            EggKind::Hole => "black-hole",
            EggKind::Bats => "bats",
            EggKind::Life => "life",
            EggKind::Dump => "hexdump",
            EggKind::Broom => "broom",
        }
    }

    /// Seconds until the grains are sent home.
    fn len(self) -> f32 {
        match self {
            EggKind::Alchemy => 7.6,
            EggKind::Hole => 6.2,
            EggKind::Bats => 7.6,
            EggKind::Life => 7.6,
            EggKind::Dump => 7.6,
            EggKind::Broom => 7.4,
        }
    }
}

/// What the hexdump egg decodes to (F10). The hex is derived from it.
pub const MESSAGE: &str = "tell your friends!";
/// Bytes per line of the hexdump.
const PER_LINE: usize = 9;

/// The hexdump's lines: offset, the bytes in hex, the text.
pub fn dump_lines() -> Vec<String> {
    MESSAGE
        .as_bytes()
        .chunks(PER_LINE)
        .enumerate()
        .map(|(i, chunk)| {
            let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
            let text: String = chunk.iter().map(|b| char::from(*b)).collect();
            format!("{:08x}  {}  |{}|", i * PER_LINE, hex.join(" "), text)
        })
        .collect()
}

/// The centre of the black hole.
const HOLE: V = V(19.5, 11.0);
const HOLE_R: f32 = 4.2;
const MOON_R: f32 = 9.5;
const BATS: usize = 34;
const WINGS: [[(f32, f32); 5]; 3] = [
    [
        (-2.0, -1.0),
        (-1.0, 0.0),
        (0.0, 0.0),
        (1.0, 0.0),
        (2.0, -1.0),
    ],
    [(-2.0, 0.0), (-1.0, 0.0), (0.0, 0.0), (1.0, 0.0), (2.0, 0.0)],
    [(-2.0, 1.0), (-1.0, 0.0), (0.0, 0.0), (1.0, 0.0), (2.0, 1.0)],
];
const WITCH: [&str; 10] = [
    "........h........",
    ".......hh........",
    "......hhhh.......",
    "....hhbbbbhh.....",
    "......ggeg.......",
    ".....rggggg......",
    "s...rrrrrr.......",
    "ssswwwwwwwwwwwwww",
    "sss...rr.gg......",
    "s................",
];

/// Materials of the alchemy egg.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mat {
    /// Still part of the letters.
    Held,
    Gold,
    Goo,
    Oil,
    Brew,
    Fire,
    Gas,
    /// Burnt, eaten or drained: invisible until it is sent home.
    Gone,
}

#[derive(Debug, Clone, Copy)]
struct Bit {
    mat: Mat,
    /// What it becomes when it leaves the letters.
    first: Mat,
    life: i32,
    dir: i32,
    eaten: u8,
    /// The tick it leaves the letters.
    at: u32,
    x: i32,
    y: i32,
    shade: u8,
    stamp: u32,
    tint: C,
}

#[derive(Debug, Clone, Copy)]
struct Spark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: i32,
    shade: u8,
    hot: bool,
}

#[derive(Debug)]
struct Alchemy {
    w: i32,
    h: i32,
    solid: (i32, i32, i32, i32),
    grid: Vec<u16>,
    bits: Vec<Bit>,
    fly: Vec<Spark>,
    n: u32,
    owed: f32,
}

const NONE: u16 = u16::MAX;

impl Alchemy {
    fn free(&self, x: i32, y: i32) -> bool {
        let b = self.solid;
        (0..self.w).contains(&x)
            && (0..self.h).contains(&y)
            && !(b.0 <= x && x < b.2 && b.1 <= y && y < b.3)
            && self.grid[(y * self.w + x) as usize] == NONE
    }
    fn who(&self, x: i32, y: i32) -> Option<usize> {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            let g = self.grid[(y * self.w + x) as usize];
            (g != NONE).then_some(usize::from(g))
        } else {
            None
        }
    }
    fn put(&mut self, i: usize, x: i32, y: i32) {
        if let (Some(b), Ok(id)) = (self.bits.get_mut(i), u16::try_from(i)) {
            b.x = x;
            b.y = y;
            self.grid[(y * self.w + x) as usize] = id;
        }
    }
    fn lift(&mut self, x: i32, y: i32) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            self.grid[(y * self.w + x) as usize] = NONE;
        }
    }
    fn go(&mut self, i: usize, x: i32, y: i32) {
        let (ox, oy) = (self.bits[i].x, self.bits[i].y);
        self.lift(ox, oy);
        self.put(i, x, y);
    }
    fn ignite(&mut self, i: usize, life: i32) {
        let b = &mut self.bits[i];
        b.mat = Mat::Fire;
        b.life = life;
    }

    /// One tick of the falling-sand world (40 a second).
    fn tick(&mut self, rng: &mut Rng) {
        self.n += 1;
        let n = self.n;
        // The letters come apart, outwards from the click.
        for i in 0..self.bits.len() {
            let b = self.bits[i];
            if b.mat == Mat::Held && n >= b.at {
                let spot = [(b.x, b.y), (b.x, b.y + 1), (b.x, b.y - 1)]
                    .into_iter()
                    .find(|(x, y)| self.free(*x, *y));
                if let Some((x, y)) = spot {
                    self.bits[i].mat = b.first;
                    self.put(i, x, y);
                }
            }
        }
        let solid = self.solid;
        let mut lit: Vec<usize> = Vec::new();
        for f in &mut self.fly {
            f.x += f.vx;
            f.y += f.vy;
            f.vy += 0.045;
            f.life -= 1;
            let (x, y) = (f.x as i32, f.y as i32);
            if (0..self.w).contains(&x) && (0..self.h).contains(&y) && f.hot {
                let g = self.grid[(y * self.w + x) as usize];
                if g != NONE && self.bits[usize::from(g)].mat == Mat::Oil {
                    lit.push(usize::from(g));
                }
            }
            if solid.0 <= x && x < solid.2 && solid.1 <= y && y < solid.3 {
                f.vy *= -0.4;
                f.y -= 1.0;
                f.vx *= 0.6;
            }
        }
        for i in lit {
            let life = 20 + rng.below(30) as i32;
            self.ignite(i, life);
        }
        self.fly.retain(|f| f.life > 0);
        for y in (0..self.h).rev() {
            let flip = (n + y as u32).is_multiple_of(2);
            for k in 0..self.w {
                let x = if flip { self.w - 1 - k } else { k };
                let Some(i) = self.who(x, y) else { continue };
                if self.bits[i].stamp == n {
                    continue;
                }
                self.bits[i].stamp = n;
                self.rule(i, rng);
            }
        }
    }

    fn vanish(&mut self, i: usize) {
        let (x, y) = (self.bits[i].x, self.bits[i].y);
        self.lift(x, y);
        self.bits[i].mat = Mat::Gone;
    }

    fn rule(&mut self, i: usize, rng: &mut Rng) {
        let Bit { mat, x, y, .. } = self.bits[i];
        if y >= self.h - 1 && mat != Mat::Gas && rng.chance(0.02) {
            self.vanish(i);
            return;
        }
        if matches!(mat, Mat::Fire | Mat::Gas) {
            self.bits[i].life -= 1;
            if self.bits[i].life <= 0 {
                if mat == Mat::Fire && rng.chance(0.45) {
                    self.bits[i].mat = Mat::Gas;
                    self.bits[i].life = 25 + rng.below(55) as i32;
                    self.bits[i].shade = 0;
                } else {
                    self.vanish(i);
                }
                return;
            }
            if mat == Mat::Fire {
                for (dx, dy) in [(0, 1), (1, 0), (-1, 0), (0, -1), (1, 1), (-1, 1)] {
                    let Some(o) = self.who(x + dx, y + dy) else {
                        continue;
                    };
                    match self.bits[o].mat {
                        Mat::Oil if rng.chance(0.22) => {
                            let life = 18 + rng.below(34) as i32;
                            self.ignite(o, life);
                        }
                        Mat::Brew if rng.chance(0.3) => {
                            self.bits[o].mat = Mat::Gas;
                            self.bits[o].life = 40 + rng.below(50) as i32;
                            self.bits[o].shade = 2;
                            self.bits[i].life = 1;
                        }
                        _ => {}
                    }
                }
                if rng.chance(0.03) && self.fly.len() < 120 {
                    self.fly.push(Spark {
                        x: x as f32,
                        y: y as f32,
                        vx: rng.range(-0.35, 0.35),
                        vy: -rng.range(0.3, 0.8),
                        life: 12 + rng.below(18) as i32,
                        shade: rng.below(2) as u8,
                        hot: false,
                    });
                }
            }
            let dx = [-1, 0, 0, 1][rng.below(4)];
            if rng.chance(if mat == Mat::Fire { 0.75 } else { 0.5 }) {
                if self.free(x + dx, y - 1) {
                    self.go(i, x + dx, y - 1);
                } else if self.free(x + dx, y) {
                    self.go(i, x + dx, y);
                }
            }
            return;
        }
        if mat == Mat::Goo {
            // Goo eats gold.
            for (dx, dy) in [(0, 1), (1, 0), (-1, 0)] {
                let Some(o) = self.who(x + dx, y + dy) else {
                    continue;
                };
                if self.bits[o].mat == Mat::Gold && rng.chance(0.06) {
                    self.bits[o].mat = Mat::Gas;
                    self.bits[o].life = 10 + rng.below(20) as i32;
                    self.bits[o].shade = 3;
                    self.bits[i].eaten += 1;
                    if self.bits[i].eaten > 2 {
                        self.vanish(i);
                        return;
                    }
                    break;
                }
            }
        }
        let (mut y, mut moved) = (y, false);
        for _ in 0..2 {
            if self.free(x, y + 1) {
                self.go(i, x, y + 1);
                y += 1;
                moved = true;
                continue;
            }
            let below = self.who(x, y + 1);
            let sinks =
                below.is_some_and(|o| matches!(self.bits[o].mat, Mat::Oil | Mat::Brew | Mat::Goo));
            if mat == Mat::Gold && sinks && rng.chance(0.4) {
                if let Some(o) = below {
                    // Gold sinks: the two change places.
                    self.lift(x, y);
                    self.lift(x, y + 1);
                    self.put(o, x, y);
                    self.put(i, x, y + 1);
                    moved = true;
                }
            }
            break;
        }
        if moved {
            return;
        }
        let d = if rng.chance(0.5) { 1 } else { -1 };
        for dx in [d, -d] {
            if self.free(x + dx, y + 1) && self.free(x + dx, y) {
                self.go(i, x + dx, y + 1);
                return;
            }
        }
        if mat == Mat::Gold || (mat == Mat::Goo && rng.chance(0.3)) {
            return;
        }
        // Thin liquids run until they find a way down; goo creeps.
        let d = self.bits[i].dir;
        let far = if mat == Mat::Goo { 2 } else { 9 };
        let mut k = 0;
        while k < far && self.free(x + d * (k + 1), y) {
            k += 1;
            if self.free(x + d * k, y + 1) {
                break;
            }
        }
        if k > 0 {
            self.go(i, x + d * k, y);
        } else {
            self.bits[i].dir = -d;
        }
    }
}

#[derive(Debug)]
struct Life {
    /// Every generation: live cells (screen half cells) and their ages.
    hist: Vec<HashMap<(i16, i16), u8>>,
    /// Which grain shows which cell.
    owner: HashMap<(i16, i16), usize>,
    cell: Vec<Option<(i16, i16)>>,
    shown: usize,
    spores: Vec<(i16, i16)>,
}

#[derive(Debug)]
enum World {
    Broom {
        /// Per grain: how it is swept off (x, y) and when it comes back.
        q: Vec<(f32, f32, f32)>,
    },
    Bats {
        /// Per bat: f, g, p, q, ax, ay, o, flap.
        b: Vec<[f32; 8]>,
    },
    Hole {
        stars: Vec<(f32, f32, f32)>,
        far: f32,
    },
    Alchemy(Box<Alchemy>),
    Life(Box<Life>),
    Dump {
        /// Per art column: screen column, speed, phase, grains above.
        cols: Vec<(f32, f32, f32)>,
        /// Per grain: its place in its column's chain, the chain's length.
        chain: Vec<(f32, f32)>,
    },
}

/// A running egg.
#[derive(Debug)]
pub struct Run {
    kind: EggKind,
    t: f32,
    world: World,
    /// The sign's top left on the screen: x in cells, y in half cells.
    ox: f32,
    oy: f32,
    w: f32,
    h2: f32,
}

impl Run {
    /// Starts `kind` for the grains, after a last click at `click`.
    pub fn new(kind: EggKind, geom: &Geom, grains: &[Grain], click: V, rng: &mut Rng) -> Self {
        let (ox, oy) = (f32::from(geom.sx), f32::from(geom.top) * 2.0);
        let (w, h2) = (f32::from(geom.w), f32::from(geom.h) * 2.0);
        let world = match kind {
            EggKind::Broom => World::Broom {
                q: grains
                    .iter()
                    .map(|_| (rng.range(0.5, 1.5), rng.range(-1.4, 0.1), rng.f()))
                    .collect(),
            },
            EggKind::Bats => World::Bats {
                b: (0..BATS)
                    .map(|_| {
                        [
                            rng.range(0.8, 1.5),
                            rng.range(0.9, 1.9),
                            rng.f() * 6.0,
                            rng.f() * 6.0,
                            rng.range(0.22, 0.46),
                            rng.range(0.25, 0.9),
                            rng.f(),
                            rng.range(9.0, 14.0),
                        ]
                    })
                    .collect(),
            },
            EggKind::Hole => World::Hole {
                stars: (0..70)
                    .map(|_| (rng.range(0.0, w) - ox, rng.range(0.0, h2) - oy, rng.f()))
                    .collect(),
                far: grains
                    .iter()
                    .map(|g| g.home.sub(HOLE).len())
                    .fold(1.0, f32::max),
            },
            EggKind::Alchemy => {
                let (gw, gh) = (i32::from(geom.w), i32::from(geom.h) * 2);
                let f = geom.floor;
                let bits = grains
                    .iter()
                    .map(|g| {
                        let d = (g.home.0 - click.0).hypot((g.home.1 - click.1) * 0.5);
                        Bit {
                            mat: Mat::Held,
                            first: match g.cell.0 {
                                0..=7 => Mat::Gold,
                                8..=14 => Mat::Goo,
                                15..=22 => Mat::Oil,
                                _ => Mat::Brew,
                            },
                            life: 0,
                            dir: if rng.chance(0.5) { 1 } else { -1 },
                            eaten: 0,
                            at: (6.0 + d * 1.7 + rng.f() * 14.0) as u32,
                            x: (g.home.0 + ox) as i32,
                            y: (g.home.1 + oy) as i32,
                            shade: if rng.chance(0.2) {
                                2
                            } else {
                                rng.below(2) as u8
                            },
                            stamp: 0,
                            tint: C::BLACK,
                        }
                    })
                    .collect();
                let fly = (0..70)
                    .map(|_| {
                        let (a, v) = (rng.range(-PI, 0.15), rng.range(0.25, 1.25));
                        Spark {
                            x: click.0 + ox,
                            y: click.1 + oy,
                            vx: a.cos() * v * 1.2,
                            vy: a.sin() * v,
                            life: 18 + rng.below(28) as i32,
                            shade: rng.below(3) as u8,
                            hot: true,
                        }
                    })
                    .collect();
                World::Alchemy(Box::new(Alchemy {
                    w: gw,
                    h: gh,
                    solid: (
                        i32::from(f.0),
                        i32::from(f.1) * 2,
                        i32::from(f.2),
                        i32::from(f.3) * 2,
                    ),
                    grid: vec![NONE; (gw * gh).max(0) as usize],
                    bits,
                    fly,
                    n: 0,
                    owed: 0.0,
                }))
            }
            EggKind::Life => World::Life(Box::new(life(geom, grains, ox, oy, rng))),
            EggKind::Dump => {
                let cols = (0..super::art::W)
                    .map(|x| {
                        let spread = (x as f32 + 0.3 + 0.4 * rng.f()) * w / super::art::W as f32;
                        (spread.floor() - ox, rng.range(20.0, 44.0), rng.f())
                    })
                    .collect();
                let mut count = [0.0f32; super::art::W];
                let mut chain: Vec<(f32, f32)> = grains
                    .iter()
                    .map(|g| {
                        let c = &mut count[usize::from(g.cell.0).min(super::art::W - 1)];
                        *c += 1.0;
                        (*c - 1.0, 0.0)
                    })
                    .collect();
                for (g, c) in grains.iter().zip(&mut chain) {
                    c.1 = count[usize::from(g.cell.0).min(super::art::W - 1)];
                }
                World::Dump { cols, chain }
            }
        };
        Self {
            kind,
            t: 0.0,
            world,
            ox,
            oy,
            w,
            h2,
        }
    }

    /// Seconds until the grains are sent home.
    pub fn len(&self) -> f32 {
        self.kind.len()
    }

    /// The targets of the sign's `Aux` and `Panel` values right now: the
    /// moon, the hole; the hexdump's panel.
    pub fn wants(&self) -> (f32, f32) {
        let t = self.t;
        let on = |a: f32, b: f32| f32::from(u8::from(t >= a && t < b));
        match self.kind {
            EggKind::Bats => (on(0.2, 6.2), 0.0),
            EggKind::Hole => (on(0.1, 4.3), 0.0),
            EggKind::Dump => (on(1.0, 5.4), on(2.3, 4.9)),
            _ => (0.0, 0.0),
        }
    }

    /// One simulation step. While `active`, rewrites the grains' aims.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        active: bool,
        kit: &Kit,
        geom: &Geom,
        grains: &[Grain],
        aims: &mut [Aim],
        aux: f32,
        rng: &mut Rng,
    ) {
        self.t += DT;
        let t = self.t;
        let (ox, oy, w) = (self.ox, self.oy, self.w);
        if let World::Alchemy(a) = &mut self.world {
            if active {
                a.owed += DT;
                while a.owed >= 1.0 / 40.0 {
                    a.owed -= 1.0 / 40.0;
                    a.tick(rng);
                }
            }
            // Sparks burn out on their own once the egg is over.
            if !active {
                a.fly.clear();
            }
        }
        if !active {
            return;
        }
        match &mut self.world {
            World::Broom { q } => {
                let span_w = w + 34.0;
                for ((g, aim), (vx, vy, o)) in grains.iter().zip(aims.iter_mut()).zip(q.iter()) {
                    let x = g.home.0 + ox;
                    let hit = 0.2 + (x + 23.0) * 2.4 / span_w;
                    let back = 4.0 + (w + 21.0 - x) * 2.9 / span_w + o * 0.35;
                    if t < hit {
                        continue;
                    }
                    if t < back {
                        // Swept off like dust.
                        let s = t - hit;
                        aim.w = 0.0;
                        aim.col = g.base().mix(kit.c(Ink::Straw), 0.4);
                        aim.alpha = clamp01(1.0 - s / 1.6);
                        if s < 0.06 {
                            aim.force = V(vx * 17.0 / 0.06, vy * 17.0 / 0.06);
                        } else if s < 1.8 {
                            aim.force = V(0.0, 30.0);
                            aim.drag = 0.4;
                        } else {
                            aim.drag = 6.0;
                        }
                    } else {
                        // Conjured back.
                        aim.w = 14.0;
                        if t < back + 0.14 {
                            aim.col = kit.c(Ink::Conjure);
                        }
                    }
                }
            }
            World::Bats { b } => {
                let n = b.len().max(1);
                let per = (grains.len() / n).max(1);
                let (mx, my) = moon(w, oy, ox, aux);
                for (i, (g, aim)) in grains.iter().zip(aims.iter_mut()).enumerate() {
                    let bi = (i * n / grains.len().max(1)).min(n - 1);
                    let [f, gg, p, q, ax, ay, o, flap] = b[bi];
                    let k = bi as f32 / n as f32;
                    let u = ease(span(t, 0.3 + k * 1.3, 1.5 + k * 1.3))
                        * (1.0 - ease(span(t, 5.2 + k * 1.2, 6.6 + k * 1.2)));
                    if u <= 0.0 {
                        continue;
                    }
                    let fly = V(
                        w / 2.0 - ox + (t * f + p).sin() * w * ax + (t * 2.3 + q).sin() * 3.0,
                        12.0 + (t * gg + q).cos() * 13.0 * ay + (t * 5.0 + p).sin() * 1.5,
                    );
                    let pose = if u > 0.05 {
                        (t * flap + bi as f32) as usize % 3
                    } else {
                        1
                    };
                    let wing = WINGS[pose][(i % per) % 5];
                    let spread = clamp01(u * 3.0);
                    aim.to = V(
                        g.home.0 + (fly.0 - g.home.0) * u + wing.0 * spread,
                        g.home.1 + (fly.1 - g.home.1) * u + wing.1 * spread,
                    );
                    aim.w = 16.0;
                    let coat = if o > 0.3 {
                        kit.c(Ink::Bat)
                    } else {
                        kit.c(Ink::Accent)
                    };
                    let over = (aim.to.0 - mx).hypot(aim.to.1 - my) < MOON_R + 1.0 && aux > 0.5;
                    aim.col = if over {
                        kit.c(Ink::BatDark)
                    } else {
                        g.base().mix(coat, u).mix(kit.bg, 0.12 * (1.0 - o))
                    };
                }
            }
            World::Hole { far, .. } => {
                let r = HOLE_R * aux;
                let disc = [
                    kit.c(Ink::Disc0),
                    kit.c(Ink::Hot),
                    kit.c(Ink::Accent),
                    kit.c(Ink::Disc3),
                ];
                for (i, (g, aim)) in grains.iter().zip(aims.iter_mut()).enumerate() {
                    let rel = g.home.sub(HOLE);
                    let (d, a0) = (rel.len(), rel.1.atan2(rel.0));
                    let t0 = 0.25 + d / *far * 1.5;
                    let out = t - 4.5 - (i % 13) as f32 / 60.0;
                    if t < t0 {
                        continue;
                    }
                    if out >= 0.0 {
                        // Thrown out, past its place, and back.
                        aim.w = 5.5;
                        aim.z = 0.5;
                        if out < 0.12 {
                            let dir = g.pos.sub(HOLE);
                            let len = dir.len().max(0.2);
                            aim.force = dir.scale(1100.0 / len);
                        }
                        aim.col = kit.peak.mix(aim.col, span(out, 0.0, 1.2));
                        continue;
                    }
                    let u = (t - t0) / 1.7;
                    if u < 1.0 {
                        // Spiralling in.
                        let k = u.powf(2.2);
                        let (rr, a) = (d * (1.0 - k), a0 + k * 5.5 + u * 0.6);
                        aim.to = V(HOLE.0 + a.cos() * rr, HOLE.1 + a.sin() * rr);
                        aim.w = 22.0;
                        aim.col = aim.col.mix(kit.peak, k);
                    } else {
                        // In the glowing disc, half behind and half in front.
                        let ring = 1.5 + ((i * 37) % 100) as f32 / 62.0;
                        let b = a0 + i as f32 + t * 7.0 / ring;
                        aim.to = V(
                            HOLE.0 + b.cos() * r * ring * 1.75,
                            HOLE.1 + b.sin() * r * ring * 0.42,
                        );
                        aim.w = 30.0;
                        let behind = b.sin() < 0.0 && aim.to.sub(HOLE).len() < r;
                        aim.col = ramp(&disc, (ring - 1.5) / 1.6);
                        aim.alpha = if behind {
                            0.0
                        } else {
                            clamp01(aux * (0.55 + 0.45 * b.cos()) + 0.15)
                        };
                    }
                }
            }
            World::Alchemy(a) => {
                let n = a.n;
                for ((g, aim), bit) in grains.iter().zip(aims.iter_mut()).zip(a.bits.iter_mut()) {
                    let shades = |inks: [Ink; 3]| kit.c(inks[usize::from(bit.shade).min(2)]);
                    match bit.mat {
                        Mat::Held => {
                            // It glows just before it lets go.
                            let near = clamp01(1.0 - (bit.at as f32 - n as f32) / 7.0);
                            aim.col = g.base().mix(kit.peak, 0.8 * near);
                            continue;
                        }
                        Mat::Gold => bit.tint = shades([Ink::Gold0, Ink::Gold1, Ink::Gold2]),
                        Mat::Goo => bit.tint = shades([Ink::Goo0, Ink::Goo1, Ink::Goo2]),
                        Mat::Oil => bit.tint = shades([Ink::Oil0, Ink::Oil1, Ink::Oil2]),
                        Mat::Brew => bit.tint = shades([Ink::Brew0, Ink::Brew1, Ink::Brew2]),
                        Mat::Fire => {
                            let fire = [
                                kit.c(Ink::Fire0),
                                kit.c(Ink::Fire1),
                                kit.c(Ink::Fire2),
                                kit.c(Ink::Fire3),
                            ];
                            let heat =
                                bit.life as f32 / 45.0 + hash(bit.x + n as i32 / 4, bit.y) * 0.3;
                            bit.tint = ramp(&fire, heat);
                        }
                        Mat::Gas => {
                            bit.tint = match bit.shade {
                                3 => kit.c(Ink::GooGas),
                                2 => kit.c(Ink::Brew2).mix(kit.peak, 0.4),
                                _ => kit.c(Ink::Gas0),
                            };
                            aim.alpha = (bit.life as f32 / 40.0).min(1.0) * 0.7;
                        }
                        Mat::Gone => {
                            aim.w = 0.0;
                            aim.drag = 8.0;
                            aim.alpha = 0.0;
                            aim.col = bit.tint;
                            continue;
                        }
                    }
                    aim.to = V(bit.x as f32 - ox, bit.y as f32 - oy);
                    aim.w = 40.0;
                    aim.col = bit.tint;
                }
            }
            World::Life(l) => {
                let last = l.hist.len().saturating_sub(1);
                let gen = if t < 4.9 {
                    (t - 0.7) * 11.0
                } else {
                    last as f32 - (t - 5.0) * 19.0
                };
                let i = (gen.max(0.0) as usize).min(last);
                if i != l.shown {
                    l.shown = i;
                    let now = &l.hist[i];
                    for c in &mut l.cell {
                        if c.is_some_and(|q| !now.contains_key(&q)) {
                            *c = None;
                        }
                    }
                    l.owner.retain(|q, _| now.contains_key(q));
                    let mut idle: Vec<usize> =
                        (0..l.cell.len()).filter(|g| l.cell[*g].is_none()).collect();
                    let mut born: Vec<(i16, i16)> = now
                        .keys()
                        .filter(|q| !l.owner.contains_key(*q))
                        .copied()
                        .collect();
                    born.sort_unstable();
                    for q in born {
                        // The nearest grain that shows nothing takes it.
                        let at = V(f32::from(q.0) - ox, f32::from(q.1) - oy);
                        let Some((slot, _)) = idle.iter().enumerate().min_by(|a, b| {
                            let d = |g: &usize| grains[*g].pos.sub(at).len();
                            d(a.1).total_cmp(&d(b.1))
                        }) else {
                            break;
                        };
                        let g = idle.swap_remove(slot);
                        l.cell[g] = Some(q);
                        l.owner.insert(q, g);
                    }
                }
                if i == 0 {
                    // The first picture is the sign itself.
                    return;
                }
                let ages = [
                    kit.c(Ink::Hot),
                    kit.c(Ink::Accent),
                    kit.c(Ink::Life2),
                    kit.c(Ink::Vio),
                    kit.c(Ink::Cyan),
                ];
                for (aim, cell) in aims.iter_mut().zip(&l.cell) {
                    match cell {
                        Some(q) => {
                            aim.to = V(f32::from(q.0) - ox, f32::from(q.1) - oy);
                            aim.w = 34.0;
                            let age = l.hist[i].get(q).copied().unwrap_or(0);
                            aim.col = ramp(&ages, f32::from(age) / 14.0);
                        }
                        None => {
                            aim.w = 0.0;
                            aim.drag = 9.0;
                            aim.alpha = 0.0;
                            aim.col = kit.c(Ink::Ghost);
                        }
                    }
                }
            }
            World::Dump { cols, chain } => {
                let cycle = self.h2 + 70.0;
                for ((g, aim), (j, n)) in grains.iter().zip(aims.iter_mut()).zip(chain.iter()) {
                    let k = hash(i32::from(g.cell.0) * 31, i32::from(g.cell.1) * 17);
                    aim.digit = t >= k * 0.7 && t < 6.45 + k * 0.8;
                    if aim.digit {
                        aim.col = aim.col.mix(kit.c(Ink::Hot), 0.5);
                    }
                    if t < 1.1 + k || t >= 5.1 + k {
                        continue;
                    }
                    // In the rain: one of a falling chain of digits.
                    let (x, v, ph) = cols[usize::from(g.cell.0).min(cols.len() - 1)];
                    let y = (ph * cycle + t * v - j * 2.0).rem_euclid(cycle) - 30.0 - oy;
                    aim.to = V(x, y);
                    aim.w = 26.0;
                    let seen = y + oy > -2.0
                        && y + oy < self.h2 + 2.0
                        && (g.pos.1 - y).abs() < 4.0
                        && (g.pos.0 - x).abs() < 1.5;
                    let tail = j / n.max(1.0);
                    aim.alpha = if seen {
                        aux.max(0.25) * (1.0 - tail).powf(1.3).max(0.12)
                    } else {
                        0.0
                    };
                    aim.col = if *j < 1.0 {
                        kit.c(Ink::Hot)
                    } else {
                        kit.c(Ink::Accent).mix(kit.c(Ink::Deep), tail)
                    };
                }
            }
        }
        let _ = geom;
    }

    /// The props behind the grains, at strength `k`.
    pub fn back(&self, sign: &Sign, pic: &mut Picture, k: f32) {
        let kit = &sign.kit;
        let (t, aux) = (self.t, sign.val(Val::Aux));
        match &self.world {
            World::Hole { stars, .. } => {
                // Starlight bends around the hole.
                for (x, y, q) in stars {
                    let rel = V(*x, *y).sub(HOLE);
                    let d = rel.len() + 0.01;
                    let bend = aux * 26.0 / d;
                    let at = V(x + rel.0 / d * bend, y + rel.1 / d * bend);
                    pic.dot(at, kit.c(Ink::Star), (0.15 + 0.5 * q) * aux);
                }
            }
            World::Bats { .. } => {
                let (mx, my) = moon(self.w, self.oy, self.ox, aux);
                let r = MOON_R as i32 + 1;
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (x, y) = (mx.floor() + dx as f32, my.floor() + dy as f32);
                        if (x - mx).hypot(y - my) >= MOON_R {
                            continue;
                        }
                        let spot = [
                            (-3.0, -2.0, 2.2),
                            (3.0, 3.0, 1.7),
                            (2.0, -5.0, 1.2),
                            (-4.0, 4.0, 1.3),
                        ]
                        .iter()
                        .any(|(a, b, q)| (x - mx - a).hypot(y - my - b) < *q);
                        let (ink, s) = if spot {
                            (Ink::MoonSpot, 0.62)
                        } else {
                            (Ink::Moon, 0.8)
                        };
                        pic.dot(V(x, y), kit.c(ink), aux * s);
                    }
                }
                pic.shine(V(mx, my), 0.6 * aux, kit.c(Ink::Moon), 16);
            }
            World::Life(l) => {
                let i = l.shown;
                // Ghosts of the cells that just died.
                for b in [3usize, 2, 1] {
                    let Some(old) = i.checked_sub(b).and_then(|j| l.hist.get(j)) else {
                        continue;
                    };
                    for q in old.keys() {
                        if !l.hist[i].contains_key(q) {
                            let at = V(f32::from(q.0) - self.ox, f32::from(q.1) - self.oy);
                            pic.dot(at, kit.c(Ink::Ghost), (0.42 - 0.11 * b as f32) * k);
                        }
                    }
                }
                // Cells no grain was free for, and the spores at the start.
                let ages = [
                    kit.c(Ink::Hot),
                    kit.c(Ink::Accent),
                    kit.c(Ink::Life2),
                    kit.c(Ink::Vio),
                    kit.c(Ink::Cyan),
                ];
                if i > 0 {
                    for (q, age) in &l.hist[i] {
                        if !l.owner.contains_key(q) {
                            let at = V(f32::from(q.0) - self.ox, f32::from(q.1) - self.oy);
                            pic.dot(at, ramp(&ages, f32::from(*age) / 14.0), k);
                        }
                    }
                } else {
                    let fade = span(t, 0.0, 0.7) * (1.0 - span(t, 7.3, 7.6));
                    for q in &l.spores {
                        let at = V(f32::from(q.0) - self.ox, f32::from(q.1) - self.oy);
                        pic.dot(at, kit.c(Ink::Hot), fade * k);
                    }
                }
            }
            _ => {}
        }
    }

    /// The props in front of the grains, at strength `k`.
    pub fn front(&self, sign: &Sign, pic: &mut Picture, k: f32) {
        let kit = &sign.kit;
        let (t, aux) = (self.t, sign.val(Val::Aux));
        match &self.world {
            World::Broom { .. } => {
                let (x0, y0, d) = broom(t, self.w, self.ox);
                // The trail of sparkles.
                for i in 0..60 {
                    let q = i as f32 / 60.0;
                    let tt = t - q * 1.1;
                    let (x, y, dd) = broom(tt, self.w, self.ox);
                    if dd != d || (d < 0.0 && tt < 4.0) || (i + (t * 14.0) as i32) % 3 == 0 {
                        continue;
                    }
                    let fi = i as f32;
                    let jx = (fi * 12.9 + (t * 12.0).floor()).sin() * 2.0;
                    let jy = (fi * 7.7).cos() * (1.0 + 5.0 * q) + 9.0 * q * q;
                    let ink = if i % 2 == 1 { Ink::Glitter } else { Ink::Trail };
                    pic.dot(V(x - d * 9.0 + jx, y + 7.0 + jy), kit.c(ink), (1.0 - q) * k);
                }
                if d > 0.0 || t > 4.0 {
                    for (r, row) in WITCH.iter().enumerate() {
                        for (c, ch) in row.chars().enumerate() {
                            let ink = match ch {
                                'h' => kit.c(Ink::Hat),
                                'b' => kit.c(Ink::Accent),
                                'g' => kit.c(Ink::Skin),
                                'e' => kit.bg,
                                'r' => kit.c(Ink::Robe),
                                's' => kit.c(Ink::Straw),
                                'w' => kit.c(Ink::Wood),
                                _ => continue,
                            };
                            let at = V(x0.floor() + d * (c as f32 - 8.0), y0.floor() + r as f32);
                            pic.dot(at, ink, k);
                        }
                    }
                    pic.shine(V(x0 - d * 6.0, y0 + 7.0), 0.25 * k, kit.c(Ink::Shine), 5);
                }
            }
            World::Hole { .. } => {
                let r = HOLE_R * aux;
                if aux > 0.05 {
                    let ri = r.ceil() as i32 + 1;
                    for dy in -ri..=ri {
                        for dx in -ri..=ri {
                            let at = V(HOLE.0.floor() + dx as f32, HOLE.1 + dy as f32);
                            let inside = at.sub(HOLE).len() < r;
                            // The front of the disc passes over the hole.
                            let front = at.1 > HOLE.1 + r * 0.28 && pic.has(at);
                            if inside && !front {
                                pic.dot(at, kit.c(Ink::Void), 1.0);
                            }
                        }
                    }
                    for i in 0..90 {
                        let b = i as f32 / 90.0 * TAU;
                        let at = V(HOLE.0 + b.cos() * (r + 0.9), HOLE.1 + b.sin() * (r + 0.9));
                        pic.dot(at, kit.c(Ink::Hot), 0.85 * aux);
                    }
                    pic.shine(HOLE, 0.5 * aux, kit.c(Ink::Accent), 14);
                }
                let wave = t - 4.55;
                if wave > 0.0 && wave < 0.9 {
                    let a = 0.7 * (1.0 - wave / 0.9) * k;
                    for i in 0..300 {
                        let b = i as f32 / 300.0 * TAU;
                        let at = V(
                            HOLE.0 + b.cos() * wave * 70.0,
                            HOLE.1 + b.sin() * wave * 46.0,
                        );
                        if !pic.has(at) {
                            pic.dot(at, kit.c(Ink::Hot), a);
                        }
                    }
                    pic.shine(HOLE, 0.9 * (1.0 - wave / 0.9) * k, kit.c(Ink::Hot), 24);
                }
            }
            World::Alchemy(a) => {
                for (g, bit) in sign.grains().iter().zip(&a.bits) {
                    if bit.mat == Mat::Fire {
                        pic.shine(g.pos, 0.05 * g.alpha * k, kit.c(Ink::Ember), 3);
                    }
                }
                for f in &a.fly {
                    let ink = [Ink::Fire3, Ink::Fire2, Ink::Fire1][usize::from(f.shade).min(2)];
                    let at = V(f.x.floor() - self.ox, f.y.floor() - self.oy);
                    pic.dot(at, kit.c(ink), clamp01(f.life as f32 / 14.0) * k);
                }
                for f in a.fly.iter().step_by(4) {
                    let at = V(f.x - self.ox, f.y - self.oy);
                    pic.shine(at, 0.05 * k, kit.c(Ink::Ember), 3);
                }
            }
            World::Dump { .. } => {
                let q = sign.val(Val::Panel) * k;
                if q <= 0.01 {
                    return;
                }
                let lines = dump_lines();
                let size = lines.first().map_or(0, String::len) as i32;
                let x0 = (i32::from(super::SW) - size) / 2;
                let tick = (t * 16.0) as i32;
                for r in 3..8 {
                    for x in -2..size + 2 {
                        pic.blank(x0 + x, r, q);
                    }
                }
                let hexa = 10 + 3 * PER_LINE;
                for (r, line) in lines.iter().enumerate() {
                    for (x, ch) in line.chars().enumerate() {
                        if ch == ' ' {
                            continue;
                        }
                        let done = t > 2.6 + r as f32 * 0.55 + x as f32 * 0.013;
                        let (ch, ink) = if !done {
                            (digit(x as i32, r as i32, tick), Ink::Deep)
                        } else if x < 8 {
                            (ch, Ink::Muted)
                        } else if x < hexa {
                            (ch, Ink::Accent)
                        } else {
                            (ch, Ink::Hot)
                        };
                        pic.glyph(x0 + x as i32, 4 + r as i32 * 2, ch, kit.on_bg(ink, q));
                    }
                }
            }
            _ => {}
        }
    }
}

/// A hex digit that changes with `tick`.
pub(crate) fn digit(x: i32, y: i32, tick: i32) -> char {
    let n = (hash(x * 7 + tick * (x.rem_euclid(5) + 1), y * 13 + tick) * 16.0) as u32;
    char::from_digit(n.min(15), 16).unwrap_or('0')
}

/// Where the moon is for `night` (0..=1), in the sign's coordinates.
fn moon(w: f32, oy: f32, ox: f32, night: f32) -> (f32, f32) {
    (w * 0.68 - ox, 13.0 + 26.0 * (1.0 - night) - oy)
}

/// Where the witch is at `t`: x, y, and the way she faces.
fn broom(t: f32, w: f32, ox: f32) -> (f32, f32, f32) {
    let span_w = w + 34.0;
    if t < 2.7 {
        let x = -17.0 + span_w * (t - 0.2) / 2.4;
        (x - ox, 7.0 + (t * 4.0).sin() * 2.2, 1.0)
    } else {
        let x = w + 17.0 - span_w * (t - 4.0) / 2.9;
        (x - ox, 4.0 + (t * 3.4).sin() * 2.5, -1.0)
    }
}

/// The Game of Life from the letters, half of the shaded cells and a few
/// spores: every generation, computed once.
fn life(geom: &Geom, grains: &[Grain], ox: f32, oy: f32, rng: &mut Rng) -> Life {
    let (w, h) = (
        i16::try_from(geom.w).unwrap_or(i16::MAX),
        i16::try_from(geom.h * 2).unwrap_or(i16::MAX),
    );
    let f = geom.floor;
    let solid = |q: &(i16, i16)| {
        let (x, y) = (i32::from(q.0), i32::from(q.1));
        i32::from(f.0) <= x
            && x < i32::from(f.2)
            && i32::from(f.1) * 2 <= y
            && y < i32::from(f.3) * 2
    };
    let mut now: HashMap<(i16, i16), u8> = HashMap::new();
    let mut cell = Vec::with_capacity(grains.len());
    let mut owner = HashMap::new();
    for (i, g) in grains.iter().enumerate() {
        let q = ((g.home.0 + ox) as i16, (g.home.1 + oy) as i16);
        if super::art::solid(g.ch) || rng.chance(0.5) {
            now.insert(q, 0);
            owner.insert(q, i);
            cell.push(Some(q));
        } else {
            cell.push(None);
        }
    }
    let spores: Vec<(i16, i16)> = (0..60)
        .map(|_| {
            (
                (f32::from(f.0) - 12.0 + rng.f() * (f32::from(f.2 - f.0) + 24.0)) as i16,
                (rng.f() * f32::from(f.1) * 2.0) as i16,
            )
        })
        .filter(|q| (0..w).contains(&q.0) && !now.contains_key(q))
        .collect();
    for q in &spores {
        now.insert(*q, 0);
    }
    let mut hist = vec![now];
    for _ in 0..46 {
        let Some(now) = hist.last() else { break };
        let mut count: HashMap<(i16, i16), u8> = HashMap::new();
        for (x, y) in now.keys() {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if dx != 0 || dy != 0 {
                        *count.entry((x + dx, y + dy)).or_insert(0) += 1;
                    }
                }
            }
        }
        let next: HashMap<(i16, i16), u8> = count
            .into_iter()
            .filter(|(q, k)| {
                (*k == 3 || (*k == 2 && now.contains_key(q)))
                    && (0..w).contains(&q.0)
                    && (0..h).contains(&q.1)
                    && !solid(q)
            })
            .map(|(q, _)| (q, now.get(&q).map_or(0, |a| a.saturating_add(1))))
            .collect();
        hist.push(next);
    }
    Life {
        hist,
        owner,
        cell,
        shown: 0,
        spores,
    }
}
