//! DEC Sixel (builtin backend) with an **adaptive palette** (renderer
//! audit D6; the fixed 6×6×6 cube turned dark greys black and gradients
//! into 4–6 bands).
//!
//! 1. **Palette**: every pixel is counted in a 6-bit-per-channel histogram
//!    (262 144 bins, with the exact colour sums). Up to [`REGISTERS`] bins
//!    become one register each; more are reduced by median cut (the box
//!    with the largest `pixels × range²` is split at its median). A
//!    register's colour is the box's dominant exact colour when one colour
//!    is most of it (flat UI colours stay exact, so flat areas stay flat),
//!    else its mean, rounded to the nearest Sixel percent (0–100).
//! 2. **Mapping**: nearest register (round to nearest, never floor), with
//!    Floyd–Steinberg error diffusion so gradients keep their steps as a
//!    fine pattern instead of bands. Errors of at most [`QUIET`] levels
//!    are dropped, so the percent rounding never speckles a flat area.
//! 3. **Encoding**: only registers a picture uses are defined. Runs of
//!    four or more equal sixels are run-length encoded (`!n`). No band
//!    separator follows the last band, so the cursor never moves below the
//!    picture (and the screen never scrolls). Inside tmux it is sent as
//!    is: tmux 3.4+ draws Sixel itself.
//!
//! Everything is linear in the pixels (the palette work is bounded by the
//! 262 144 bins), deterministic, and runs on the encode job's blocking
//! thread, never the UI thread.
//!
//! A finished picture can be cut to its top-left part without any of
//! that ([`cropped`]: one pass over its bytes), which is how an older
//! picture stays on screen, pixel for pixel, in a rect that shrank
//! (renderer audit run 3, S4).

use std::io::Write as _;

/// Colour registers used at most (xterm has 1024, VT340 had 16; 256 is
/// what every Sixel terminal hexe detects takes).
pub const REGISTERS: usize = 256;

/// Bits kept per channel in the histogram.
const BITS: u32 = 6;

/// Histogram bins (`2^(3 × BITS)`).
const BINS: usize = 1 << (3 * BITS);

/// Diffused errors of at most this many levels (of 255) per channel are
/// dropped: below what rounding a colour to Sixel percent costs.
const QUIET: i32 = 2;

/// What the histogram knows about one bin.
#[derive(Debug, Clone, Copy, Default)]
struct Bin {
    /// Pixels in it.
    count: u32,
    /// Their channel sums (saturating; 16 Mpx of white still fit).
    sum: [u32; 3],
    /// The bin's majority colour candidate (Boyer–Moore) and its vote.
    top: [u8; 3],
    vote: u32,
}

/// The bin of an RGB colour.
fn bin_of(r: u8, g: u8, b: u8) -> usize {
    let q = |c: u8| usize::from(c >> (8 - BITS));
    (q(r) << (2 * BITS)) | (q(g) << BITS) | q(b)
}

/// A bin's coordinate (0..64) on `axis` (0 red, 1 green, 2 blue).
fn coord(bin: usize, axis: usize) -> usize {
    (bin >> ((2 - axis) * BITS as usize)) & ((1 << BITS) - 1)
}

/// A percent (0–100) as an 8-bit level, what the terminal shows for it.
fn level(percent: u32) -> u8 {
    ((percent * 255 + 50) / 100).min(255) as u8
}

/// An 8-bit level as the nearest Sixel percent.
fn percent(level: u8) -> u32 {
    (u32::from(level) * 100 + 127) / 255
}

/// The colours of a picture: one register per entry, as Sixel percents,
/// and the bins each register stands for.
struct Palette {
    /// Register colours in percent per channel.
    percents: Vec<[u32; 3]>,
    /// The same as 8-bit levels (what error diffusion compares with).
    levels: Vec<[i32; 3]>,
    /// The register of each histogram bin: its box's for a bin the
    /// picture uses, the nearest one (filled when first asked) for the
    /// others ([`NONE`]: not asked yet).
    nearest: Vec<u16>,
}

/// "Not looked up yet" in [`Palette::nearest`].
const NONE: u16 = u16::MAX;

impl Palette {
    /// The palette of `rgb` (3 bytes a pixel).
    fn of(rgb: &[u8]) -> Self {
        let mut bins = vec![Bin::default(); BINS];
        for &[r, g, b] in rgb.as_chunks::<3>().0 {
            let bin = &mut bins[bin_of(r, g, b)];
            bin.count = bin.count.saturating_add(1);
            bin.sum[0] = bin.sum[0].saturating_add(u32::from(r));
            bin.sum[1] = bin.sum[1].saturating_add(u32::from(g));
            bin.sum[2] = bin.sum[2].saturating_add(u32::from(b));
            if bin.vote == 0 {
                bin.top = [r, g, b];
                bin.vote = 1;
            } else if bin.top == [r, g, b] {
                bin.vote = bin.vote.saturating_add(1);
            } else {
                bin.vote -= 1;
            }
        }
        let used: Vec<usize> = (0..BINS).filter(|&i| bins[i].count > 0).collect();
        let boxes = median_cut(used, &bins);
        let mut percents: Vec<[u32; 3]> = Vec::with_capacity(boxes.len());
        let mut nearest = vec![NONE; BINS];
        for members in &boxes {
            let colour = representative(members, &bins);
            let p = [percent(colour[0]), percent(colour[1]), percent(colour[2])];
            // Two boxes may round to one percent triple: one register.
            let register = match percents.iter().position(|q| *q == p) {
                Some(i) => i,
                None => {
                    percents.push(p);
                    percents.len() - 1
                }
            };
            // A colour of the picture maps to its own box's register (so a
            // flat colour is exactly its register); only colours error
            // diffusion makes up are searched for ([`Palette::index`]).
            for &m in members {
                nearest[m] = u16::try_from(register).unwrap_or(0);
            }
        }
        if percents.is_empty() {
            percents.push([0, 0, 0]);
        }
        let levels = percents
            .iter()
            .map(|p| p.map(|c| i32::from(level(c))))
            .collect();
        Self {
            percents,
            levels,
            nearest,
        }
    }

    /// The register nearest to `c` (levels, may be outside 0–255 after
    /// error diffusion).
    fn index(&mut self, c: [i32; 3]) -> usize {
        let clamp = |v: i32| v.clamp(0, 255) as u8;
        let (r, g, b) = (clamp(c[0]), clamp(c[1]), clamp(c[2]));
        let bin = bin_of(r, g, b);
        let hit = self.nearest[bin];
        if hit != NONE {
            return usize::from(hit);
        }
        // The bin's centre stands for every colour in it (at most 2
        // levels off, below a register's spacing).
        let half = 1 << (8 - BITS - 1);
        let centre = |v: u8| i32::from(v & !((1 << (8 - BITS)) - 1)) + half;
        let (cr, cg, cb) = (centre(r), centre(g), centre(b));
        let mut best = (0usize, i64::MAX);
        for (i, l) in self.levels.iter().enumerate() {
            let d = |a: i32, b: i32| i64::from(a - b) * i64::from(a - b);
            // Luma-weighted, as the eye tells greens apart best.
            let dist = 2 * d(cr, l[0]) + 4 * d(cg, l[1]) + 3 * d(cb, l[2]);
            if dist < best.1 {
                best = (i, dist);
            }
        }
        self.nearest[bin] = u16::try_from(best.0).unwrap_or(0);
        best.0
    }
}

/// The colour a box of bins is shown as: its dominant exact colour when
/// one colour is at least half of it, else the mean of its pixels.
fn representative(members: &[usize], bins: &[Bin]) -> [u8; 3] {
    let mut count = 0u64;
    let mut sum = [0u64; 3];
    let mut top = ([0u8; 3], 0u32);
    for &i in members {
        let b = &bins[i];
        count += u64::from(b.count);
        for (s, v) in sum.iter_mut().zip(b.sum) {
            *s += u64::from(v);
        }
        if b.vote > top.1 {
            top = (b.top, b.vote);
        }
    }
    // A majority vote of `v` means the candidate occurred at least `v`
    // times, so this only passes when it really is half of the box.
    if u64::from(top.1) * 2 >= count && count > 0 {
        return top.0;
    }
    let mean = |s: u64| ((s + count / 2) / count.max(1)).min(255) as u8;
    [mean(sum[0]), mean(sum[1]), mean(sum[2])]
}

/// The longest axis of a box of bins and its split score (`pixels ×
/// range²`; 0 for a box that cannot be split).
fn measure(members: &[usize], bins: &[Bin]) -> (usize, u64) {
    let mut axis = (0usize, 0usize);
    for a in 0..3 {
        let lo = members.iter().map(|&m| coord(m, a)).min().unwrap_or(0);
        let hi = members.iter().map(|&m| coord(m, a)).max().unwrap_or(0);
        if hi - lo > axis.1 {
            axis = (a, hi - lo);
        }
    }
    let count: u64 = members.iter().map(|&m| u64::from(bins[m].count)).sum();
    let range = axis.1 as u64;
    (axis.0, count * range * range)
}

/// `used` bins grouped into at most [`REGISTERS`] boxes: one per bin when
/// they fit, else by median cut.
fn median_cut(used: Vec<usize>, bins: &[Bin]) -> Vec<Vec<usize>> {
    if used.len() <= REGISTERS {
        return used.into_iter().map(|b| vec![b]).collect();
    }
    let first = measure(&used, bins);
    let mut boxes: Vec<(Vec<usize>, usize, u64)> = vec![(used, first.0, first.1)];
    while boxes.len() < REGISTERS {
        // The box whose split removes the most error; a score of 0 is a
        // single bin (or bins on one point) and cannot be split.
        let Some((at, _)) = boxes
            .iter()
            .enumerate()
            .filter(|(_, b)| b.2 > 0 && b.0.len() > 1)
            .max_by_key(|(_, b)| b.2)
        else {
            break;
        };
        let (mut members, axis, _) = boxes.swap_remove(at);
        members.sort_unstable_by_key(|&m| coord(m, axis));
        let total: u64 = members.iter().map(|&m| u64::from(bins[m].count)).sum();
        let mut seen = 0u64;
        let mut cut = 1;
        for (i, &m) in members.iter().enumerate() {
            seen += u64::from(bins[m].count);
            if seen * 2 >= total {
                cut = i + 1;
                break;
            }
        }
        // Both halves keep at least one bin.
        let cut = cut.clamp(1, members.len() - 1);
        let right = members.split_off(cut);
        for half in [members, right] {
            let (axis, score) = measure(&half, bins);
            boxes.push((half, axis, score));
        }
    }
    boxes.into_iter().map(|b| b.0).collect()
}

/// The register of every pixel of `rgb` (`w × h`), by Floyd–Steinberg
/// error diffusion onto `palette`.
fn dither(rgb: &[u8], w: usize, h: usize, palette: &mut Palette) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    // Errors carried into this row and the next, ×16, with one cell of
    // margin on each side.
    let mut now = vec![[0i32; 3]; w + 2];
    let mut next = vec![[0i32; 3]; w + 2];
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) * 3;
            let Some(&[r, g, b]) = rgb.get(at..at + 3) else {
                continue;
            };
            let own = [i32::from(r), i32::from(g), i32::from(b)];
            // A pixel whose own colour is a register (a flat panel, solid
            // text) is shown as exactly that: the error of its neighbours
            // stops here instead of speckling the flat area.
            let exact = palette.index(own);
            let level = palette.levels[exact];
            if (0..3).all(|c| (own[c] - level[c]).abs() <= QUIET) {
                out[y * w + x] = exact as u8;
                continue;
            }
            let carried = now[x + 1];
            let want = [
                own[0] + carried[0] / 16,
                own[1] + carried[1] / 16,
                own[2] + carried[2] / 16,
            ];
            let i = palette.index(want);
            out[y * w + x] = i as u8;
            let got = palette.levels[i];
            for c in 0..3 {
                // Three quarters of the error go on (so it dies out
                // instead of wandering), and never more than a register's
                // worth: a colour far outside the palette must not smear
                // across the row.
                let e = ((want[c] - got[c]) * 3 / 4).clamp(-48, 48);
                now[x + 2][c] += e * 7;
                next[x][c] += e * 3;
                next[x + 1][c] += e * 5;
                next[x + 2][c] += e;
            }
        }
        std::mem::swap(&mut now, &mut next);
        next.fill([0; 3]);
    }
    out
}

fn rle(out: &mut Vec<u8>, row: &[u8]) {
    let mut i = 0;
    while i < row.len() {
        let c = row[i];
        let mut n = 1;
        while i + n < row.len() && row[i + n] == c {
            n += 1;
        }
        let ch = 63 + c;
        if n >= 4 {
            let _ = write!(out, "!{n}");
            out.push(ch);
        } else {
            out.extend(std::iter::repeat_n(ch, n));
        }
        i += n;
    }
}

/// The register of every pixel of `rgb` (`w × h`, 3 bytes a pixel) and
/// the registers' colours in Sixel percent: the picture as the terminal
/// will show it.
pub fn quantize(rgb: &[u8], w: u32, h: u32) -> (Vec<u8>, Vec<[u32; 3]>) {
    let (wu, hu) = (w as usize, h as usize);
    let mut palette = Palette::of(rgb.get(..wu * hu * 3).unwrap_or(rgb));
    let indices = dither(rgb, wu, hu, &mut palette);
    (indices, palette.percents)
}

/// The DCS that draws `rgb` (`w × h`, 3 bytes a pixel) at the cursor.
pub fn encode(rgb: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let (indices, percents) = quantize(rgb, w, h);
    let size = percents.len();
    let mut used = vec![false; size];
    for &i in &indices {
        if let Some(u) = used.get_mut(usize::from(i)) {
            *u = true;
        }
    }
    let mut out = Vec::with_capacity(wu * hu / 2 + 4096);
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");
    for (i, p) in percents.iter().enumerate().filter(|(i, _)| used[*i]) {
        let _ = write!(out, "#{i};2;{};{};{}", p[0], p[1], p[2]);
    }
    let bands = hu.div_ceil(6);
    // One row of sixels per register, reused from band to band.
    let mut masks: Vec<Vec<u8>> = vec![Vec::new(); size];
    let mut live = vec![false; size];
    let mut order: Vec<usize> = Vec::new();
    for band in 0..bands {
        for &c in &order {
            live[c] = false;
        }
        order.clear();
        for dy in 0..6 {
            let y = band * 6 + dy;
            if y >= hu {
                break;
            }
            let Some(row) = indices.get(y * wu..(y + 1) * wu) else {
                break;
            };
            for (x, &c) in row.iter().enumerate() {
                let c = usize::from(c);
                if c >= size {
                    continue;
                }
                if !live[c] {
                    live[c] = true;
                    order.push(c);
                    masks[c].clear();
                    masks[c].resize(wu, 0);
                }
                masks[c][x] |= 1 << dy;
            }
        }
        for (k, &c) in order.iter().enumerate() {
            if k > 0 {
                out.push(b'$');
            }
            let _ = write!(out, "#{c}");
            rle(&mut out, &masks[c]);
        }
        if band + 1 < bands {
            out.push(b'-');
        }
    }
    out.extend_from_slice(b"\x1b\\");
    out
}
/// The pixel rows of an `h` px tall picture that are sent: all of them,
/// but inside tmux only its whole bands of six. tmux draws Sixel itself
/// and takes a picture to be as tall as its bands, so a last band of
/// fewer than six rows made the picture a cell row taller than its rect
/// whenever the rect's pixel height was no multiple of six, and it
/// covered the footer below it (seen in foot inside tmux 3.5a). Up to
/// five pixel rows at the bottom are left to the half blocks under it.
pub fn rows_shown(h: u32, tmux: bool) -> u32 {
    if tmux && h >= 6 {
        h - h % 6
    } else {
        h
    }
}

/// Longest Sixel escape cut by [`cropped`] in the draw step; a longer one
/// is cut on the blocking pool (`super::cut`, run 4 R4-1). Measured in a
/// release build: 3 ms for the 600 kB of an 873 × 972 px
/// page, about 5 ms a megabyte; writing those bytes to the terminal
/// takes longer.
pub const CROP_MAX_BYTES: usize = 2 * 1024 * 1024;

/// The top-left `w × h` pixels of the picture in `seq` (from [`encode`]),
/// as a DCS of its own: the same registers and the same sixels, cut off
/// (renderer audit run 3, S4: an older picture shown in a smaller rect
/// keeps its pixels instead of falling back to half blocks). One pass
/// over the bytes, no palette work. `None` when `seq` is not what
/// [`encode`] writes, or the part
/// asked for is empty or not inside the picture.
pub fn cropped(seq: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    const HEAD: &[u8] = b"\x1bP0;1;0q\"1;1;";
    if w == 0 || h == 0 {
        return None;
    }
    let body = seq.strip_prefix(HEAD)?.strip_suffix(b"\x1b\\")?;
    let mut at = 0usize;
    // A decimal number at `at`.
    let number = |at: &mut usize| -> Option<u32> {
        let start = *at;
        let mut n = 0u32;
        while let Some(d) = body.get(*at).filter(|b| b.is_ascii_digit()) {
            n = n.checked_mul(10)?.checked_add(u32::from(d - b'0'))?;
            *at += 1;
        }
        (*at > start).then_some(n)
    };
    let full_w = number(&mut at)?;
    if body.get(at) != Some(&b';') {
        return None;
    }
    at += 1;
    let full_h = number(&mut at)?;
    if w > full_w || h > full_h {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() / 2 + 64);
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");
    // Pixel rows of the band being read that are kept (0: none, stop).
    let rows_in = |band: u32| h.saturating_sub(band.saturating_mul(6)).min(6);
    let (mut band, mut x) = (0u32, 0u32);
    let mut keep_rows = rows_in(0);
    while let Some(&b) = body.get(at) {
        at += 1;
        match b {
            b'#' => {
                let start = at - 1;
                number(&mut at)?;
                // A register's colour (`#n;2;r;g;b`) or its selection.
                while body.get(at) == Some(&b';') {
                    at += 1;
                    number(&mut at)?;
                }
                out.extend_from_slice(body.get(start..at)?);
            }
            b'$' => {
                x = 0;
                out.push(b'$');
            }
            b'-' => {
                band += 1;
                x = 0;
                keep_rows = rows_in(band);
                if keep_rows == 0 {
                    break;
                }
                out.push(b'-');
            }
            b'!' | b'?'..=b'~' => {
                let (n, sixel) = if b == b'!' {
                    let n = number(&mut at)?;
                    let s = *body.get(at).filter(|s| (b'?'..=b'~').contains(s))?;
                    at += 1;
                    (n, s)
                } else {
                    (1, b)
                };
                let keep = n.min(w.saturating_sub(x));
                x = x.saturating_add(n);
                if keep == 0 {
                    continue;
                }
                // The rows below the cut are cleared in the last band.
                let bits = (sixel - b'?') & ((1u8 << keep_rows) - 1);
                let ch = b'?' + bits;
                if keep >= 4 {
                    let _ = write!(out, "!{keep}");
                    out.push(ch);
                } else {
                    out.extend(std::iter::repeat_n(ch, keep as usize));
                }
            }
            _ => return None,
        }
    }
    out.extend_from_slice(b"\x1b\\");
    Some(out)
}
