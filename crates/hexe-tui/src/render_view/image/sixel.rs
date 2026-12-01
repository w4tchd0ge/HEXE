//! DEC Sixel (builtin backend). The palette is the fixed 6×6×6 colour cube
//! (216 registers; every pixel maps to its nearest level per channel, no
//! dithering): simple, deterministic and fast, which is what a preview
//! needs. Only registers a picture uses are defined. Runs of four or more
//! equal sixels are run-length encoded (`!n`). No band separator follows
//! the last band, so the cursor never moves below the picture (and the
//! screen never scrolls). Inside tmux it is sent as is: tmux 3.4+ draws
//! Sixel itself.

use std::io::Write as _;

/// Levels per channel in the colour cube.
const LEVELS: u32 = 6;

/// The register of an RGB pixel.
fn register(r: u8, g: u8, b: u8) -> usize {
    let q = |c: u8| u32::from(c) * LEVELS / 256;
    (q(r) * LEVELS * LEVELS + q(g) * LEVELS + q(b)) as usize
}

/// Register `i`'s colour in Sixel percent (0–100) per channel.
fn percent(i: usize) -> (u32, u32, u32) {
    let i = i as u32;
    let p = |l: u32| l * 100 / (LEVELS - 1);
    (
        p(i / (LEVELS * LEVELS)),
        p(i / LEVELS % LEVELS),
        p(i % LEVELS),
    )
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

/// The DCS that draws `rgb` (`w × h`, 3 bytes a pixel) at the cursor.
pub fn encode(rgb: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let px = |x: usize, y: usize| -> usize {
        match rgb.get((y * wu + x) * 3..(y * wu + x) * 3 + 3) {
            Some(&[r, g, b]) => register(r, g, b),
            _ => 0,
        }
    };
    let size = (LEVELS * LEVELS * LEVELS) as usize;
    let mut used = vec![false; size];
    for y in 0..hu {
        for x in 0..wu {
            used[px(x, y)] = true;
        }
    }
    let mut out = Vec::with_capacity(wu * hu / 2 + 4096);
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");
    for (i, _) in used.iter().enumerate().filter(|(_, u)| **u) {
        let (r, g, b) = percent(i);
        let _ = write!(out, "#{i};2;{r};{g};{b}");
    }
    let bands = hu.div_ceil(6);
    let mut masks: Vec<Option<Vec<u8>>> = vec![None; size];
    let mut order: Vec<usize> = Vec::new();
    for band in 0..bands {
        for m in masks.iter_mut() {
            *m = None;
        }
        order.clear();
        for dy in 0..6 {
            let y = band * 6 + dy;
            if y >= hu {
                break;
            }
            for x in 0..wu {
                let c = px(x, y);
                let m = masks[c].get_or_insert_with(|| {
                    order.push(c);
                    vec![0; wu]
                });
                m[x] |= 1 << dy;
            }
        }
        for (k, &c) in order.iter().enumerate() {
            if k > 0 {
                out.push(b'$');
            }
            let _ = write!(out, "#{c}");
            if let Some(m) = &masks[c] {
                rle(&mut out, m);
            }
        }
        if band + 1 < bands {
            out.push(b'-');
        }
    }
    out.extend_from_slice(b"\x1b\\");
    out
}
