//! Drawing the sign: a pure function of its state. [`paint`] composes a
//! [`Picture`] (half cells, glyphs and soft light over the whole screen),
//! [`Picture::render`] writes the cells that differ from the plain
//! background into a buffer, mapped to the terminal's colour depth.
//! [`still`] draws the resting art for screens and settings without
//! motion.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use super::{art, clamp01, ease, under, Rng, Sign, State, Val, ART_X, ART_Y, SH, SW, V};
use crate::theme::sign::{ramp, Ink, Kit, C};
use crate::theme::Depth;

/// One frame of the sign over the whole screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    w: i32,
    h: i32,
    /// The background, lit by lightning.
    base: C,
    plain: C,
    half: Vec<Option<C>>,
    glyphs: Vec<Option<(char, C)>>,
    glow: Vec<(f32, C)>,
    /// The sign's top left: column, half row.
    ox: i32,
    oy: i32,
}

/// One cell of a [`Picture`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Px {
    /// Its character.
    pub ch: char,
    /// Its foreground.
    pub fg: C,
    /// Its background.
    pub bg: C,
    /// Its upper and lower half, for a half-block cell.
    halves: (Option<C>, Option<C>),
}

impl Picture {
    fn new(w: u16, h: u16, plain: C, base: C, ox: i32, oy: i32) -> Self {
        let (w, h) = (i32::from(w), i32::from(h));
        let cells = (w * h).max(0) as usize;
        Self {
            w,
            h,
            base,
            plain,
            half: vec![None; cells * 2],
            glyphs: vec![None; cells],
            glow: vec![(0.0, C::BLACK); cells],
            ox,
            oy,
        }
    }

    /// Width and height in cells.
    #[cfg(test)]
    pub fn size(&self) -> (u16, u16) {
        (
            u16::try_from(self.w).unwrap_or(0),
            u16::try_from(self.h).unwrap_or(0),
        )
    }

    fn slot(&self, x: i32, y: i32) -> Option<usize> {
        ((0..self.w).contains(&x) && (0..self.h * 2).contains(&y))
            .then_some((y * self.w + x) as usize)
    }

    fn half_at(&self, x: i32, y: i32) -> Option<C> {
        self.slot(x, y).and_then(|i| self.half[i])
    }

    /// Paints the screen half cell (`x`, `y`) with `c` at strength `a`.
    pub(super) fn put(&mut self, x: i32, y: i32, c: C, a: f32) {
        if a <= 0.02 {
            return;
        }
        if let Some(i) = self.slot(x, y) {
            let under = self.half[i].unwrap_or(self.base);
            self.half[i] = Some(under.mix(c, a));
        }
    }

    fn screen(&self, at: V) -> (i32, i32) {
        (at.0.floor() as i32 + self.ox, at.1.floor() as i32 + self.oy)
    }

    /// Paints the half cell at `at` (the sign's coordinates).
    pub(super) fn dot(&mut self, at: V, c: C, a: f32) {
        let (x, y) = self.screen(at);
        self.put(x, y, c, a);
    }

    /// True when something was painted at `at`.
    pub(super) fn has(&self, at: V) -> bool {
        let (x, y) = self.screen(at);
        self.half_at(x, y).is_some()
    }

    /// Soft light around `at` on the cells' backgrounds.
    pub(super) fn shine(&mut self, at: V, k: f32, c: C, rx: i32) {
        if k <= 0.01 {
            return;
        }
        let (x, y) = self.screen(at);
        for dx in -rx..=rx {
            for dy in -1..=1 {
                let far = 1.0 + (dx * dx) as f32 * 0.4 + (dy * dy) as f32 * 2.0;
                self.light(x + dx, y.div_euclid(2) + dy, k / far, c);
            }
        }
    }

    fn light(&mut self, x: i32, row: i32, k: f32, c: C) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&row) {
            let g = &mut self.glow[(row * self.w + x) as usize];
            *g = ((g.0 + k).min(0.55), c);
        }
    }

    /// A character at column `x`, row `row` of the sign.
    pub(super) fn glyph(&mut self, x: i32, row: i32, ch: char, c: C) {
        self.glyph_at(x + self.ox, row + self.oy.div_euclid(2), ch, c);
    }

    fn glyph_at(&mut self, x: i32, row: i32, ch: char, c: C) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&row) {
            self.glyphs[(row * self.w + x) as usize] = Some((ch, c));
        }
    }

    /// Fades what is behind column `x`, row `row` of the sign by `q`.
    pub(super) fn blank(&mut self, x: i32, row: i32, q: f32) {
        let (x, row) = (x + self.ox, row + self.oy.div_euclid(2));
        for y in [row * 2, row * 2 + 1] {
            if let Some(i) = self.slot(x, y) {
                self.half[i] = self.half[i].map(|c| c.mix(self.base, q));
            }
        }
        if (0..self.w).contains(&x) && (0..self.h).contains(&row) {
            let i = (row * self.w + x) as usize;
            self.glyphs[i] = self.glyphs[i].map(|(ch, c)| (ch, c.mix(self.base, q)));
        }
    }

    /// The cell at column `x`, row `y`; `None` where the picture leaves
    /// the plain background.
    pub fn cell(&self, x: u16, y: u16) -> Option<Px> {
        let (x, y) = (i32::from(x), i32::from(y));
        if !(0..self.w).contains(&x) || !(0..self.h).contains(&y) {
            return None;
        }
        let i = (y * self.w + x) as usize;
        let (up, down) = (self.half_at(x, y * 2), self.half_at(x, y * 2 + 1));
        let (k, tint) = self.glow[i];
        let bg = self.base.mix(tint, k);
        if let Some((ch, fg)) = self.glyphs[i] {
            // A character stands in front: what is behind is its background.
            let behind = match (ch, up, down) {
                ('▀', _, Some(d)) => d,
                ('▄', Some(u), _) => u,
                (_, Some(u), Some(d)) => u.mix(d, 0.5),
                (_, Some(c), None) | (_, None, Some(c)) => c.mix(bg, 0.5),
                _ => bg,
            };
            return Some(Px {
                ch,
                fg,
                bg: behind,
                halves: (None, None),
            });
        }
        match (up, down) {
            (None, None) => (bg.diff(self.plain) > 0.004).then_some(Px {
                ch: ' ',
                fg: bg,
                bg,
                halves: (None, None),
            }),
            (Some(u), d) => Some(Px {
                ch: '▀',
                fg: u,
                bg: d.unwrap_or(bg),
                halves: (up, down),
            }),
            (None, Some(d)) => Some(Px {
                ch: '▄',
                fg: d,
                bg,
                halves: (up, down),
            }),
        }
    }

    /// The colours of a cell's two halves, as the eye sees them (the
    /// tests measure how much a frame changes with this).
    #[cfg(test)]
    pub fn seen(&self, x: u16, y: u16) -> (C, C) {
        match self.cell(x, y) {
            None => (self.plain, self.plain),
            Some(p) => match p.ch {
                '▀' => (p.fg, p.bg),
                '▄' => (p.bg, p.fg),
                ' ' => (p.bg, p.bg),
                ch => {
                    let cover = match ch {
                        '█' | '▓' | '▒' | '░' => art::shade(ch),
                        _ => 0.4,
                    };
                    let c = p.bg.mix(p.fg, cover);
                    (c, c)
                }
            },
        }
    }

    /// Writes the picture's cells into `buf` (inside `area`), in `kit`'s
    /// colour depth. Cells the picture leaves plain are not touched.
    pub fn render(&self, kit: &Kit, buf: &mut Buffer, area: Rect) {
        let area = area.intersection(buf.area);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                let Some(p) = self.cell(x - area.x, y - area.y) else {
                    continue;
                };
                let Some(cell) = buf.cell_mut(Position::new(x, y)) else {
                    continue;
                };
                // The last row is the authorised-use line's: only light
                // reaches it, nothing falls over the words.
                if y + 1 == area.bottom() && p.ch != ' ' {
                    continue;
                }
                if kit.depth == Depth::C16 {
                    // No backgrounds: the terminal's own colours differ
                    // too much to mix on.
                    let (ch, fg) = match (p.ch, p.halves) {
                        ('▀' | '▄', (u, d)) => {
                            let (u, d) = (u.and_then(|c| kit.out(c)), d.and_then(|c| kit.out(c)));
                            match (u, d) {
                                (Some(u), Some(_)) => ('█', u),
                                (Some(u), None) => ('▀', u),
                                (None, Some(d)) => ('▄', d),
                                (None, None) => continue,
                            }
                        }
                        (' ', _) => continue,
                        (ch, _) => match kit.out(p.fg) {
                            Some(fg) => (ch, fg),
                            None => continue,
                        },
                    };
                    cell.set_char(ch);
                    cell.set_style(Style::default().fg(fg));
                    continue;
                }
                let (Some(fg), Some(bg)) = (kit.out(p.fg), kit.out(p.bg)) else {
                    continue;
                };
                if p.ch == ' ' {
                    // Only light: what is written there stays.
                    cell.set_bg(bg);
                    continue;
                }
                cell.set_char(p.ch);
                cell.set_style(Style::default().fg(fg).bg(bg));
            }
        }
    }
}

/// The light stripe's path around the sign: clockwise from the top left.
fn stripe_path() -> Vec<(i32, i32)> {
    let (w, h) = (i32::from(SW), i32::from(SH));
    let mut p: Vec<(i32, i32)> = (0..w).map(|x| (x, 0)).collect();
    p.extend((1..h - 1).map(|y| (w - 1, y)));
    p.extend((0..w).rev().map(|x| (x, h - 1)));
    p.extend((1..h - 1).rev().map(|y| (0, y)));
    p
}

fn stripe_char(x: i32, y: i32) -> char {
    let (w, h) = (i32::from(SW), i32::from(SH));
    match (x == 0, x == w - 1, y == 0, y == h - 1) {
        (true, _, true, _) => '▗',
        (_, true, true, _) => '▖',
        (true, _, _, true) => '▝',
        (_, true, _, true) => '▘',
        (_, _, true, _) => '▄',
        (_, _, _, true) => '▀',
        (true, ..) => '▐',
        _ => '▌',
    }
}

/// The picture of `sign`.
pub(super) fn paint(sign: &Sign) -> Picture {
    let kit = &sign.kit;
    let g = sign.geom;
    let (w, h) = (i32::from(g.w), i32::from(g.h));
    let (accent, hot) = (kit.c(Ink::Accent), kit.c(Ink::Hot));
    // Lightning lights the whole screen, softly.
    let flash: f32 = sign
        .strikes
        .iter()
        .zip([0.22, 0.22, 0.42])
        .filter_map(|(age, amp)| age.filter(|a| *a < 1.0).map(|a| amp * (-a / 0.13).exp()))
        .fold(0.0, f32::max);
    let base = kit.bg.mix(kit.c(Ink::Storm), flash);
    let oy = g.oy(sign.val(Val::Lift));
    let mut pic = Picture::new(g.w, g.h, kit.bg, base, i32::from(g.sx), oy);
    let clock = sign.clock;

    // The floor grid behind the sign.
    let floor = sign.val(Val::Floor);
    if floor > 0.01 {
        let y0 = (i32::from(g.mid) + i32::from(SH) + 1) * 2;
        // The last row stays free: the authorised-use line.
        let end = (h - 1) * 2;
        let deep = (end - y0).max(1) as f32;
        let mag = kit.c(Ink::Mag);
        let wf = w as f32;
        for yy in y0..end {
            let near = (yy - y0) as f32 / deep;
            let k = floor * if yy == y0 { 0.8 } else { 0.16 + 0.42 * near };
            let c = base.mix(mag.mix(accent, near), k);
            let a = 5.0 / (near + 0.16) + clock * 2.2;
            let b = 5.0 / (near + 1.0 / deep + 0.16) + clock * 2.2;
            // The horizon, and lines across that come closer.
            if yy == y0 || a.floor() != b.floor() {
                for x in 0..w {
                    if let Some(i) = pic.slot(x, yy) {
                        pic.half[i] = Some(c);
                    }
                }
                continue;
            }
            // Lines into the distance, drawn without gaps.
            for n in -9..=9 {
                let n = n as f32;
                let xa = wf / 2.0 - 0.5 + n * wf * 0.055 * (1.0 + 3.4 * near);
                let xb = wf / 2.0 - 0.5 + n * wf * 0.055 * (1.0 + 3.4 * (near + 1.0 / deep));
                let lo = xa.min(xb).floor() as i32;
                for x in lo..(xa.max(xb).floor() as i32).max(lo + 1) {
                    if let Some(i) = pic.slot(x, yy) {
                        pic.half[i] = Some(c);
                    }
                }
            }
        }
    }

    // Lightning.
    for (bolt, age) in sign.bolts.iter().zip(sign.strikes) {
        let Some(q) = age.filter(|q| *q < 0.46) else {
            continue;
        };
        let k = 1.0 - ease(clamp01((q - 0.14) / 0.32));
        let reach = (q / 0.05 + 0.15) * 2.0 * h as f32;
        for (x, y, b) in bolt {
            if f32::from(*y) < reach {
                let c = if *b > 0.9 { kit.peak } else { kit.c(Ink::Bolt) };
                pic.put(i32::from(*x), i32::from(*y), c, k * (b * 1.35).min(1.0));
            }
        }
    }

    // What lives in the sign, behind the letters.
    let wet = ease(sign.val(Val::Under));
    if wet > 0.01 {
        let field = sign.fx.draw(kit);
        for y in 0..under::H {
            for x in 0..under::W {
                if let Some(c) = field.at(x, y) {
                    pic.put(i32::from(g.sx) + 1 + x as i32, oy + 2 + y as i32, c, wet);
                }
            }
        }
    }

    let egg = sign.val(Val::Egg);
    if let Some(run) = &sign.egg {
        if egg > 0.01 {
            run.back(sign, &mut pic, egg);
        }
    }

    // The grains: at rest her characters, in flight half cells.
    let (retro, scan) = (sign.val(Val::Retro), sign.val(Val::Scan));
    let tick = (clock * 16.0) as i32;
    let mut present = 0.0;
    let mut i = 0;
    let grains = sign.grains();
    while let Some(first) = grains.get(i) {
        let pair = grains
            .get(i + 1)
            .filter(|n| n.cell == first.cell)
            .map_or(1, |_| 2);
        let cell = &grains[i..i + pair];
        i += pair;
        present += first.alpha * pair as f32;
        let (cx, cy) = (i32::from(first.cell.0), i32::from(first.cell.1));
        let lined = (cy + (clock * 14.0) as i32) % 3 == 0;
        let ink = |c: C| {
            if lined {
                c.mix(kit.bg, 0.22 * scan)
            } else {
                c
            }
        };
        if cell.iter().all(|gr| gr.resting()) {
            if first.alpha > 0.02 {
                let ch = if first.digit {
                    super::eggs::digit(cx, cy, tick)
                } else {
                    first.ch
                };
                pic.glyph(
                    i32::from(ART_X) + cx,
                    i32::from(ART_Y) + cy,
                    ch,
                    base.mix(ink(first.col), first.alpha),
                );
            }
            continue;
        }
        for gr in cell {
            if gr.alpha <= 0.02 {
                continue;
            }
            let at = V(gr.pos.0 + 0.5, gr.pos.1 + 0.5);
            if gr.digit {
                let (x, row) = (at.0.floor() as i32, at.1.div_euclid(2.0) as i32);
                pic.glyph(
                    x,
                    row,
                    super::eggs::digit(x, row, tick),
                    base.mix(gr.col, gr.alpha),
                );
                continue;
            }
            // Colours split while a grain flies in (the retro look).
            let fringe = retro * clamp01(gr.vel.0.abs() / 30.0);
            if fringe > 0.05 {
                let off = 1.0 + (gr.vel.0.abs() / 60.0).min(1.0);
                pic.dot(
                    V(at.0 - off, at.1),
                    kit.c(Ink::Cyan),
                    0.5 * gr.alpha * fringe,
                );
                pic.dot(
                    V(at.0 + off, at.1),
                    kit.c(Ink::Mag),
                    0.5 * gr.alpha * fringe,
                );
            }
            pic.dot(at, ink(gr.col), gr.alpha * art::shade(gr.ch));
        }
    }
    present /= grains.len().max(1) as f32;

    // The art's own drips, until the effects come on.
    let drips = sign.val(Val::Drips) * present;
    if drips > 0.03 {
        let c = base.mix(accent.mix(kit.bg, 0.55).mix(accent, 0.2), drips);
        for y in art::BODY..art::ROWS {
            for x in 0..art::W {
                let ch = art::at(x, y);
                if ch != ' ' {
                    pic.glyph(
                        i32::from(ART_X) + x as i32,
                        i32::from(ART_Y) + y as i32,
                        ch,
                        c,
                    );
                }
            }
        }
    }

    if let Some(run) = &sign.egg {
        if egg > 0.01 {
            run.front(sign, &mut pic, egg);
        }
    }

    // The light stripe around the sign.
    let on = sign.val(Val::Stripe);
    if on > 0.01 {
        let run_power = sign.val(Val::Run);
        let path = stripe_path();
        let n = path.len() as f32;
        let dim = accent.mix(kit.bg, 0.52);
        let tip = on * (n / 2.0 + 1.0);
        let row0 = oy.div_euclid(2);
        let (sw, sh) = (i32::from(SW), i32::from(SH));
        for (i, (x, y)) in path.iter().enumerate() {
            let fi = i as f32;
            // It draws itself from the top left, both ways round.
            let j = fi.min(n - fi);
            if j > tip {
                continue;
            }
            let run = [0.0, n / 2.0]
                .into_iter()
                .map(|k| (-(sign.phase + k - fi).rem_euclid(n) / 9.0).exp())
                .fold(0.0, f32::max)
                * run_power;
            let first = (-(tip - j).abs() / 2.0).exp() * clamp01((1.0 - on) * 12.0);
            let c = dim.mix(accent, run * 1.3);
            let peak = if first > run { kit.peak } else { hot };
            let c = c.mix(peak, clamp01((run - 0.35).max(first) * 1.3));
            pic.glyph(*x, *y, stripe_char(*x, *y), c);
            let lit = run.max(first);
            if lit < 0.08 {
                continue;
            }
            // Its glow on the cells next to it.
            for dx in -2..=2i32 {
                for dy in -1..=1i32 {
                    let (gx, gy) = (x + dx, y + dy);
                    let on_path = (gx == 0 || gx == sw - 1 || gy == 0 || gy == sh - 1)
                        && (0..sw).contains(&gx)
                        && (0..sh).contains(&gy);
                    if on_path || gy >= sh {
                        continue;
                    }
                    let k = 0.11 * lit / (1 + dx.abs() + dy.abs()) as f32;
                    pic.light(i32::from(g.sx) + gx, row0 + gy, k, accent);
                }
            }
        }
    }

    // Sparks crawl over the letters after the strike.
    let crackle = sign.val(Val::Crackle);
    if crackle > 0.05 && sign.state != State::Storm {
        let mut r = Rng::new((clock * 14.0) as u64 + 77);
        let row0 = oy.div_euclid(2);
        for _ in 0..(16.0 * crackle) as usize {
            let mut x = i32::from(g.sx) + 3 + r.below(33) as i32;
            let mut y = row0 + 2 + r.below(6) as i32;
            let ink = if r.chance(0.4) {
                kit.peak
            } else {
                kit.c(Ink::Bolt)
            };
            let c = base.mix(ink, 0.4 + 0.6 * crackle);
            for _ in 0..2 + r.below(3) {
                let free = (0..w).contains(&x)
                    && (0..h).contains(&y)
                    && pic.glyphs[(y * w + x) as usize].is_none();
                if free {
                    pic.glyph_at(x, y, ['╱', '╲', '─', '│', '╳'][r.below(5)], c);
                }
                x += if r.chance(0.5) { 1 } else { -1 };
                y += [0, 0, 1, -1][r.below(4)];
            }
        }
    }

    // Each click chips some gold off.
    for chip in &sign.chips {
        let q = chip.age;
        let mut r = Rng::new(chip.seed);
        let f = g.floor;
        for _ in 0..12 {
            let (a, v) = (r.range(0.0, std::f32::consts::TAU), r.range(4.0, 15.0));
            let x = chip.x + a.cos() * v * q * 1.4;
            let y = chip.y * 2.0 + a.sin() * v * q + 45.0 * q * q;
            // They fall behind the picker, not over it.
            let behind = x >= f32::from(f.0) && x < f32::from(f.2) && y >= f32::from(f.1) * 2.0;
            if !behind {
                pic.put(x as i32, y as i32, hot, 1.0 - q / 0.7);
            }
        }
    }
    pic
}

/// The resting sign without motion: her art in the theme's accent, with
/// the light stripe's frame when `framed`. `at` is the top left of the
/// frame (`framed`) or of the letters.
pub fn still(kit: &Kit, buf: &mut Buffer, at: Position, framed: bool) {
    let accent = kit.c(Ink::Accent);
    let body = [
        accent.mix(kit.c(Ink::Hot), 0.35),
        accent,
        accent.mix(kit.c(Ink::Deep), 0.25),
    ];
    let halo = accent.mix(kit.bg, 0.55);
    let style = |c: C, solid: bool| match kit.depth {
        // Without colour the letters are bold and the shading plain.
        Depth::None if solid => Style::default().add_modifier(Modifier::BOLD),
        Depth::None => Style::default(),
        _ => Style::default().fg(kit.out(c).unwrap_or(Color::Reset)),
    };
    let mut set = |x: usize, y: usize, ch: char, st: Style| {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return;
        };
        if let Some(cell) = buf.cell_mut(Position::new(at.x + x, at.y + y)) {
            cell.set_char(ch);
            cell.set_style(st);
        }
    };
    let rows = if framed { art::ROWS } else { art::BODY };
    let (dx, dy) = if framed {
        (usize::from(ART_X), usize::from(ART_Y))
    } else {
        (0, 0)
    };
    for y in 0..rows {
        for x in 0..art::W {
            let ch = art::at(x, y);
            if ch == ' ' {
                continue;
            }
            let c = if y >= art::BODY {
                halo.mix(accent, 0.2)
            } else if art::solid(ch) {
                ramp(&body, (y as f32 + 0.5) / art::BODY as f32)
            } else {
                halo
            };
            set(dx + x, dy + y, ch, style(c, art::solid(ch)));
        }
    }
    if framed {
        let dim = accent.mix(kit.bg, 0.52);
        for (x, y) in stripe_path() {
            set(x as usize, y as usize, stripe_char(x, y), style(dim, false));
        }
    }
}
