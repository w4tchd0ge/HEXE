//! Encoders (byte-exact), half blocks at every depth, fitting, backend
//! selection, the store and the terminal layer.

use std::sync::Arc;

use hexe_core::render::{Category, GraphicsProtocol as G, PixelPage, RenderOutput, Rendered};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::*;
use crate::theme::Depth;

/// A 2 × 2 picture: red, green / blue, transparent white.
fn tiny() -> PixelPage {
    PixelPage {
        id: 1,
        width: 2,
        height: 2,
        rgba: vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 0,
        ],
        format: "PNG",
        source: (2, 2),
        text_not_drawn: false,
        page: None,
    }
}

/// A 4 × 4 gradient (left to right black → white, top half red tint).
fn gradient() -> PixelPage {
    let mut rgba = Vec::new();
    for y in 0..4u8 {
        for x in 0..4u8 {
            let v = x * 85;
            let r = if y < 2 { 255 } else { v };
            rgba.extend_from_slice(&[r, v, v, 255]);
        }
    }
    PixelPage {
        id: 2,
        width: 4,
        height: 4,
        rgba,
        format: "PNG",
        source: (4, 4),
        text_not_drawn: false,
        page: None,
    }
}

fn mode(protocol: G) -> ImageMode {
    ImageMode {
        protocol,
        cell: (2, 2),
        ..ImageMode::default()
    }
}

fn key(page: &PixelPage, cols: u16, rows: u16, mode: ImageMode) -> ImageKey {
    ImageKey {
        id: page.id,
        cols,
        rows,
        mode,
        crop: None,
        clip: None,
    }
}

/// Escapes as readable text: ESC as `␛`, BEL as `␇`.
fn show(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace('\x1b', "␛")
        .replace('\x07', "␇")
}

#[test]
fn kitty_is_byte_exact_for_a_tiny_picture() {
    let p = tiny();
    let rgb = halfblocks::scaled_rgb(&p, 2, 2, [0, 0, 0]);
    assert_eq!(rgb, [255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
    assert_eq!(
        kitty::encode(&rgb, 2, 2, 1, 1, 7, false),
        b"\x1b_Ga=T,f=24,s=2,v=2,i=7,c=1,r=1,C=1,q=2,m=0;/wAAAP8AAAD/AAAA\x1b\\"
    );
    assert_eq!(
        kitty::encode(&rgb, 2, 2, 1, 1, 7, true),
        b"\x1bPtmux;\x1b\x1b_Ga=T,f=24,s=2,v=2,i=7,c=1,r=1,C=1,q=2,m=0;/wAAAP8AAAD/AAAA\x1b\x1b\\\x1b\\"
    );
    assert_eq!(kitty::delete(7, false), b"\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
}

#[test]
fn kitty_chunks_and_compresses_large_payloads() {
    // 64 × 64 noise (xorshift): compressed but still several chunks.
    let mut x = 0x2545_f491u32;
    let rgb: Vec<u8> = (0..64u32 * 64 * 3)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8
        })
        .collect();
    let out = kitty::encode(&rgb, 64, 64, 8, 4, 9, false);
    let text = String::from_utf8(out).unwrap();
    let parts: Vec<&str> = text.split("\x1b\\").filter(|s| !s.is_empty()).collect();
    assert!(parts.len() > 1, "{} chunk(s)", parts.len());
    assert!(parts[0].starts_with("\x1b_Ga=T,f=24,s=64,v=64,i=9,c=8,r=4,C=1,q=2,o=z,m=1;"));
    for mid in &parts[1..parts.len() - 1] {
        assert!(mid.starts_with("\x1b_Gm=1,q=2;"), "{mid:.20}");
    }
    assert!(parts[parts.len() - 1].starts_with("\x1b_Gm=0,q=2;"));
    for p in &parts {
        let payload = p.split(';').nth(1).unwrap_or_default();
        assert!(payload.len() <= kitty::CHUNK);
    }
    assert_ne!(kitty::next_id(), 0);
}

/// Audit D2: `preserveAspectRatio=1`, so a wrong cell size letterboxes the
/// picture instead of squeezing it.
#[test]
fn iterm2_frames_a_png_of_the_picture_and_keeps_its_aspect() {
    use base64::Engine as _;
    let p = tiny();
    let rgb = halfblocks::scaled_rgb(&p, 2, 2, [0, 0, 0]);
    let out = iterm2::encode(&rgb, 2, 2, 3, 1, false).unwrap();
    let png = iterm2::png(&rgb, 2, 2).unwrap();
    let mut want = format!(
        "\x1b]1337;File=inline=1;size={};width=3;height=1;preserveAspectRatio=1;doNotMoveCursor=1:",
        png.len()
    )
    .into_bytes();
    want.extend_from_slice(
        base64::engine::general_purpose::STANDARD
            .encode(&png)
            .as_bytes(),
    );
    want.push(0x07);
    assert_eq!(out, want);
    insta::assert_snapshot!("iterm2_tiny", show(&out));
    // The PNG holds exactly the pixels.
    let back = image::load_from_memory(&png).unwrap().to_rgb8();
    assert_eq!(back.as_raw(), &rgb);
    let wrapped = iterm2::encode(&rgb, 2, 2, 3, 1, true).unwrap();
    assert!(wrapped.starts_with(b"\x1bPtmux;\x1b\x1b]1337;"));
    assert!(wrapped.ends_with(b"\x07\x1b\\"));
}

#[test]
fn sixel_is_byte_exact_for_a_tiny_picture() {
    let p = tiny();
    let rgb = halfblocks::scaled_rgb(&p, 2, 2, [0, 0, 0]);
    assert_eq!(
        show(&sixel::encode(&rgb, 2, 2)),
        "␛P0;1;0q\"1;1;2;2#0;2;0;0;0#1;2;0;0;100#2;2;0;100;0#3;2;100;0;0\
         #3@?$#2?@$#1A?$#0?A␛\\"
    );
}

#[test]
fn sixel_bands_and_runs() {
    // 10 × 7 of one colour: a run-length row in band one, a second band
    // for the seventh row, no band separator after the last.
    let rgb = vec![255u8; 10 * 7 * 3];
    let s = show(&sixel::encode(&rgb, 10, 7));
    assert_eq!(s, "␛P0;1;0q\"1;1;10;7#0;2;100;100;100#0!10~-#0!10@␛\\");
}

/// The colour (0–255 per channel) the terminal shows for pixel `i` of a
/// quantized picture.
fn shown_rgb(indices: &[u8], palette: &[[u32; 3]], i: usize) -> [u32; 3] {
    palette[usize::from(indices[i])].map(|p| (p * 255 + 50) / 100)
}

/// A 256 × `h` picture whose rows cycle through hues, so it has far more
/// colours than registers.
fn rainbow(h: u32) -> Vec<u8> {
    let mut rgb = Vec::new();
    for y in 0..h {
        for x in 0..256u32 {
            let (a, b) = (x as u8, (y * 37 % 256) as u8);
            rgb.extend_from_slice(&[a, b, a.wrapping_mul(3) ^ b]);
        }
    }
    rgb
}

/// Audit D6: GitHub's dark panels (`#0d1117`, `#161b22`, `#21262d`) were
/// all black or navy in the fixed colour cube. Each keeps its own
/// register, none is black, none shifts its hue, and a flat panel stays
/// flat (no dither speckle), also when the rest of the picture fights
/// for the 256 registers.
#[test]
fn sixel_keeps_dark_greys_distinct_and_off_black() {
    let greys: [[u8; 3]; 4] = [
        [0x0d, 0x11, 0x17],
        [0x16, 0x1b, 0x22],
        [0x21, 0x26, 0x2d],
        [0, 0, 0],
    ];
    for contested in [false, true] {
        let (w, panel_h) = (256u32, 32u32);
        let mut rgb = Vec::new();
        for _ in 0..panel_h {
            for x in 0..w {
                rgb.extend_from_slice(&greys[(x / 64) as usize]);
            }
        }
        let mut h = panel_h;
        if contested {
            rgb.extend_from_slice(&rainbow(64));
            h += 64;
        }
        let (indices, palette) = sixel::quantize(&rgb, w, h);
        assert!(palette.len() <= sixel::REGISTERS, "{}", palette.len());
        if contested {
            assert!(palette.len() > 128, "{} registers used", palette.len());
        }
        let mut registers = Vec::new();
        for (n, grey) in greys.iter().enumerate() {
            let first = indices[n * 64];
            // Flat: the whole panel is one register.
            for y in 0..panel_h as usize {
                for x in 0..64 {
                    assert_eq!(
                        indices[y * 256 + n * 64 + x],
                        first,
                        "panel {n} speckles at {x},{y} (contested: {contested})"
                    );
                }
            }
            let shown = shown_rgb(&indices, &palette, n * 64);
            for c in 0..3 {
                assert!(
                    shown[c].abs_diff(u32::from(grey[c])) <= 2,
                    "panel {n} {grey:?} shown as {shown:?}"
                );
            }
            if n < 3 {
                assert_ne!(palette[usize::from(first)], [0, 0, 0], "panel {n} is black");
                // Still a blue-leaning grey, not navy: red < green < blue,
                // close together.
                assert!(shown[0] < shown[1] && shown[1] < shown[2], "{shown:?}");
                assert!(shown[2] - shown[0] < 20, "{shown:?}");
            }
            registers.push(first);
        }
        registers.sort_unstable();
        registers.dedup();
        assert_eq!(registers.len(), 4, "contested: {contested}");
    }
}

/// Audit D6: a smooth gradient fell into 4–6 bands. A 256-step grey ramp
/// keeps more than 32 levels, rises monotonically on average, and stays
/// grey; so does a ramp inside a picture with far more colours than
/// registers.
#[test]
fn sixel_gradients_keep_their_levels() {
    for contested in [false, true] {
        let (w, ramp_h) = (256u32, 16u32);
        let mut rgb = Vec::new();
        for _ in 0..ramp_h {
            for x in 0..w {
                rgb.extend_from_slice(&[x as u8; 3]);
            }
        }
        let mut h = ramp_h;
        if contested {
            rgb.extend_from_slice(&rainbow(64));
            h += 64;
        }
        let (indices, palette) = sixel::quantize(&rgb, w, h);
        assert!(palette.len() <= sixel::REGISTERS);
        let ramp = (ramp_h * w) as usize;
        let mut levels: Vec<[u32; 3]> = indices[..ramp]
            .iter()
            .map(|&i| palette[usize::from(i)])
            .collect();
        levels.sort_unstable();
        levels.dedup();
        assert!(
            levels.len() > 32,
            "{} levels (contested: {contested})",
            levels.len()
        );
        // The mean brightness of each 16-px-wide block rises, and matches
        // the source (dithering keeps the average).
        let mut last = -1.0f64;
        for block in 0..16usize {
            let mut sum = [0.0f64; 3];
            for y in 0..ramp_h as usize {
                for x in 0..16usize {
                    let c = shown_rgb(&indices, &palette, y * 256 + block * 16 + x);
                    for (s, v) in sum.iter_mut().zip(c) {
                        *s += f64::from(v);
                    }
                }
            }
            let n = 16.0 * f64::from(ramp_h);
            let [r, g, b] = sum.map(|s| s / n);
            // Still grey on average (no colour cast from its neighbours
            // in the palette).
            assert!(
                (r - g).abs() < 6.0 && (g - b).abs() < 6.0,
                "block {block} is tinted: {r:.1} {g:.1} {b:.1} (contested: {contested})"
            );
            let mean = (r + g + b) / 3.0;
            let want = block as f64 * 16.0 + 7.5;
            assert!(mean > last, "block {block}: {mean} after {last}");
            assert!((mean - want).abs() < 6.0, "block {block}: {mean} vs {want}");
            last = mean;
        }
    }
}

/// Audit D6: the adaptive palette stays cheap. A 2560 × 1600 picture (a
/// page with flat panels, text-like noise and gradients) encodes within a
/// CPU budget on the calling thread, here in an unoptimised build; the
/// work is linear in the pixels.
#[test]
fn sixel_encode_of_a_large_picture_stays_within_a_cpu_budget() {
    let (w, h) = (2560u32, 1600u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    let mut seed = 0x2545_f491u32;
    for y in 0..h {
        for x in 0..w {
            let px = if y < 400 {
                // A sky gradient.
                [(x / 10) as u8, (y / 2) as u8, 255 - (y / 4) as u8]
            } else if y < 1200 {
                // Dark panels with light "text".
                if (x / 7 + y / 13) % 5 == 0 {
                    [201, 209, 217]
                } else {
                    [0x0d, 0x11, 0x17]
                }
            } else {
                // A photo: noise.
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                [seed as u8, (seed >> 8) as u8, (seed >> 16) as u8]
            };
            rgb.extend_from_slice(&px);
        }
    }
    let work = crate::testkit::cpu::Work::start();
    let out = sixel::encode(&rgb, w, h);
    let cpu = work.cpu();
    assert!(
        cpu < std::time::Duration::from_secs(20),
        "2560 × 1600 Sixel took {cpu:?} of CPU"
    );
    assert!(out.starts_with(b"\x1bP0;1;0q\"1;1;2560;1600#"));
    assert!(out.ends_with(b"\x1b\\"));
    // At most 256 registers are defined.
    let head = String::from_utf8_lossy(&out[..out.len().min(16 * 1024)]).into_owned();
    assert!(head.matches(";2;").count() <= sixel::REGISTERS);
}

/// A dump of half-block cells: one row per line, `glyph fg/bg` per cell.
fn dump(cells: &[HalfCell], cols: usize) -> String {
    let c = |c: Color| match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Indexed(i) => format!("i{i}"),
        Color::Reset => "-".into(),
        other => format!("{other:?}"),
    };
    cells
        .chunks(cols)
        .map(|row| {
            row.iter()
                .map(|h| format!("{} {}/{}", h.symbol, c(h.fg), c(h.bg)))
                .collect::<Vec<_>>()
                .join("  ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn halfblocks_at_every_depth() {
    let p = gradient();
    for (name, depth, light) in [
        ("halfblocks_truecolor", Depth::TrueColor, false),
        ("halfblocks_256", Depth::C256, false),
        ("halfblocks_16", Depth::C16, false),
        ("halfblocks_no_colour", Depth::None, false),
        ("halfblocks_no_colour_light", Depth::None, true),
    ] {
        let m = ImageMode {
            depth,
            light,
            ..mode(G::Halfblocks)
        };
        let cells = halfblocks::encode(&p, &key(&p, 4, 2, m));
        assert_eq!(cells.len(), 8);
        insta::assert_snapshot!(name, dump(&cells, 4));
    }
}

#[test]
fn transparency_shows_the_background() {
    let p = tiny();
    let m = ImageMode {
        bg: [10, 20, 30],
        ..mode(G::Halfblocks)
    };
    let cells = halfblocks::encode(&p, &key(&p, 2, 1, m));
    assert_eq!(cells[1].bg, Color::Rgb(10, 20, 30));
    assert_eq!(cells[0].fg, Color::Rgb(255, 0, 0));
    assert_eq!(
        halfblocks::nearest_16(crate::theme::color::Rgb(250, 5, 5)),
        9
    );
}

#[test]
fn backend_selection_matrix() {
    use ImageBackend::{Builtin as B, RatatuiImage as R};
    // (setting, compiled, tmux, passthrough) → (backend, notice)
    let cases = [
        (B, false, false, false, B, None),
        (B, true, true, true, B, None),
        (R, false, false, false, B, Some(NOT_COMPILED)),
        (R, false, true, true, B, Some(NOT_COMPILED)),
        (R, true, false, false, R, None),
        (R, true, false, true, R, None),
        (R, true, true, false, B, Some(NEEDS_PASSTHROUGH)),
        (R, true, true, true, R, None),
    ];
    for (choice, compiled, tmux, pass, want, note) in cases {
        assert_eq!(
            select(choice, compiled, tmux, pass),
            (want, note),
            "{choice:?} compiled={compiled} tmux={tmux} passthrough={pass}"
        );
    }
    // This build.
    assert_eq!(
        select(R, RATATUI_IMAGE_COMPILED, false, false).0 == R,
        cfg!(feature = "render-ratatui-image")
    );
    assert_eq!(ImageBackend::parse("ratatui-image"), Some(R));
    assert_eq!(ImageBackend::parse("sixel"), None);
}

#[test]
fn fitting_keeps_the_aspect_and_never_upscales() {
    let px = ImageMode {
        cell: (10, 20),
        ..mode(G::Kitty)
    };
    // 400 × 200 px in a 100 × 40 area: natural size, 40 × 10 cells.
    assert_eq!(fit(400, 200, (100, 40), &px), (40, 10));
    // Too wide: scaled to the width, aspect kept.
    assert_eq!(fit(4000, 1000, (100, 40), &px), (100, 13));
    // Too tall: 100 × 4000 px at a fifth is 20 px wide, two cells.
    assert_eq!(fit(100, 4000, (100, 40), &px), (2, 40));
    // Tiny: one cell at least.
    assert_eq!(fit(1, 1, (100, 40), &px), (1, 1));
    // Half blocks: one pixel per half cell.
    let hb = ImageMode {
        cell: (10, 20),
        ..mode(G::Halfblocks)
    };
    assert_eq!(fit(16, 16, (100, 40), &hb), (16, 8));
    // 1000 × 1000 half-block pixels of 10 × 10 screen px: 80 × 40 cells.
    assert_eq!(fit(1000, 1000, (100, 40), &hb), (80, 40));
    // A hostile cell size is clamped.
    let huge = ImageMode {
        cell: (u16::MAX, u16::MAX),
        ..mode(G::Sixel)
    };
    assert_eq!(huge.cell_px(), (64, 64));
    let k = key(&tiny(), 300, 300, huge);
    let (w, h) = target_px(&k);
    assert!(w <= MAX_ENCODE_SIDE && h <= MAX_ENCODE_SIDE);
    assert_eq!(
        centre(Rect::new(10, 5, 20, 10), 4, 2),
        Rect::new(18, 9, 4, 2)
    );
}

fn rendered(page: PixelPage) -> ImageRef {
    ImageRef(Arc::new(Rendered {
        category: Category::RasterImage,
        renderer: "image",
        renderer_name: "Image",
        output: RenderOutput::Pixels(page),
        notes: vec![],
        build_notes: vec![],
        alternatives: vec![],
        decoded_len: 0,
        width: None,
    }))
}

fn placement(store: &mut ImageStore, rect: Rect, mode: ImageMode) -> ImagePlacement {
    let page = tiny();
    let k = key(&page, rect.width, rect.height, mode);
    store.start(k);
    assert!(store.finish(k, Some(Arc::new(encode(&page, &k)))));
    ImagePlacement {
        rect,
        key: k,
        source: rendered(page),
        ready: true,
        occluded: false,
        stale: None,
        under: 0,
        blank: false,
    }
}

/// A kitty picture ready to show in `rect` (tests of what draws around
/// pictures).
pub fn sample(rect: Rect) -> ImagePlacement {
    placement(&mut ImageStore::default(), rect, mode(G::Kitty))
}

#[test]
fn the_layer_writes_once_and_deletes_kitty_pictures() {
    let mut store = ImageStore::default();
    let area = Rect::new(0, 0, 40, 10);
    let p = placement(&mut store, Rect::new(3, 2, 2, 1), mode(G::Kitty));
    let id = store.get(&p.key).and_then(|e| e.kitty_id).unwrap();
    let mut layer = layer::ImageLayer::default();
    let mut out = Vec::new();
    assert!(layer
        .sync(area, std::slice::from_ref(&p), &store, &mut out)
        .unwrap());
    let s = show(&out);
    assert!(s.starts_with("␛7␛[3;4H␛_Ga=T,"), "{s}");
    assert!(s.ends_with("␛\\␛8"), "{s}");
    // Unchanged: nothing written.
    out.clear();
    assert!(!layer
        .sync(area, std::slice::from_ref(&p), &store, &mut out)
        .unwrap());
    assert!(out.is_empty());
    // Covered by an overlay: deleted until uncovered.
    let mut covered = p.clone();
    covered.occluded = true;
    assert!(layer
        .sync(area, std::slice::from_ref(&covered), &store, &mut out)
        .unwrap());
    assert_eq!(out, kitty::delete(id, false));
    out.clear();
    layer
        .sync(area, std::slice::from_ref(&p), &store, &mut out)
        .unwrap();
    assert!(show(&out).contains("a=T"));
    // Gone (pane closed): deleted, no ghost.
    out.clear();
    layer.sync(area, &[], &store, &mut out).unwrap();
    assert_eq!(out, kitty::delete(id, false));
    assert_eq!(layer.shown(), 0);
}

#[test]
fn the_layer_rewrites_after_a_resize_and_skips_half_blocks() {
    let mut store = ImageStore::default();
    let p = placement(&mut store, Rect::new(0, 0, 2, 1), mode(G::Sixel));
    let mut layer = layer::ImageLayer::default();
    let mut out = Vec::new();
    layer
        .sync(
            Rect::new(0, 0, 40, 10),
            std::slice::from_ref(&p),
            &store,
            &mut out,
        )
        .unwrap();
    assert!(show(&out).contains("␛P0;1;0q"));
    out.clear();
    layer
        .sync(
            Rect::new(0, 0, 50, 10),
            std::slice::from_ref(&p),
            &store,
            &mut out,
        )
        .unwrap();
    assert!(show(&out).contains("␛P0;1;0q"), "resized: written again");
    // Not ready, or half blocks only, or outside the screen: nothing.
    let hb = placement(&mut store, Rect::new(0, 0, 2, 1), mode(G::Halfblocks));
    let mut pending = p.clone();
    pending.ready = false;
    let mut off = p.clone();
    off.rect = Rect::new(49, 9, 2, 1);
    let mut fresh = layer::ImageLayer::default();
    out.clear();
    assert!(!fresh
        .sync(
            Rect::new(0, 0, 50, 10),
            &[hb, pending, off],
            &store,
            &mut out
        )
        .unwrap());
}

#[test]
fn occlusion_is_read_from_the_finished_frame() {
    let mut store = ImageStore::default();
    let rect = Rect::new(1, 1, 2, 1);
    let mut p = placement(&mut store, rect, mode(G::Kitty));
    let mut buf = Buffer::empty(Rect::new(0, 0, 10, 4));
    let enc = Arc::clone(store.get(&p.key).unwrap());
    draw_cells(&enc, rect, &mut buf);
    mark_occluded(std::slice::from_mut(&mut p), &buf, &store);
    assert!(!p.occluded);
    buf.set_string(2, 1, "x", ratatui::style::Style::default());
    mark_occluded(std::slice::from_mut(&mut p), &buf, &store);
    assert!(p.occluded);
}

fn last(page: &PixelPage, cols: u16, rows: u16, m: ImageMode) -> LastPicture {
    let k = key(page, cols, rows, m);
    LastPicture {
        key: k,
        enc: Arc::new(encode(page, &k)),
        source: rendered(page.clone()),
        page: false,
    }
}

/// Audit D7, R6, R11: the old encoding stands in at the new rect at its
/// own size, its top-left part when it does not fit: never scaled. Its
/// own pixels are shown, the whole picture or the part left (kitty crops;
/// a Sixel is cut; an iTerm2 picture is framed again from the pixels
/// kept: run 3, S4), and never across colour depths.
#[test]
fn an_old_encoding_is_cropped_to_the_new_rect() {
    let page = gradient();
    let big = Rect::new(2, 1, 40, 20);
    let small = Rect::new(2, 1, 10, 3);
    let zoomed = |g| ImageMode {
        cell: (4, 4),
        ..mode(g)
    };
    // 20 × 8 cells of 2 × 2 px: a 40 × 16 px picture.
    let l = last(&page, 20, 8, mode(G::Kitty));
    assert_eq!(target_px(&l.key), (40, 16));
    // Shrunk: its top-left 10 × 3 cells, and kitty shows that part of the
    // same pixels (a source rectangle): 2 px a cell both ways, as encoded.
    let s = stale_for(&l, &mode(G::Kitty), small, false).unwrap();
    assert_eq!((s.rect, s.pixels), (small, true));
    let old = l.enc.escape.clone().unwrap();
    let new = l.enc.escape_for(&l.key, 10, 3).unwrap();
    let head = String::from_utf8_lossy(&new[..new.len().min(120)]).into_owned();
    assert!(head.contains(",w=20,h=6,c=10,r=3,C=1"), "{head}");
    assert_eq!(new.len(), old.len() + ",w=20,h=6".len(), "only the header");
    // One side fits: only the other is cut.
    let s = stale_for(&l, &mode(G::Kitty), Rect::new(0, 0, 30, 2), false).unwrap();
    assert_eq!((s.rect, s.pixels), (Rect::new(0, 0, 20, 2), true));
    let new = l.enc.escape_for(&l.key, 20, 2).unwrap();
    let head = String::from_utf8_lossy(&new[..new.len().min(120)]).into_owned();
    assert!(head.contains(",w=40,h=4,c=20,r=2,C=1"), "{head}");
    // Grown: as it is, in the middle for a centred picture.
    let s = stale_for(&l, &mode(G::Kitty), big, true).unwrap();
    assert_eq!((s.rect, s.pixels), (Rect::new(12, 7, 20, 8), true));
    assert!(matches!(
        l.enc.escape_for(&l.key, 20, 8),
        Some(std::borrow::Cow::Borrowed(_))
    ));
    // Never enlarged.
    assert!(l.enc.escape_for(&l.key, 40, 16).is_none());
    assert!(l.enc.escape_for(&l.key, 0, 3).is_none());
    // Another cell size: kitty is sized in cells, both sides alike.
    assert!(stale_for(&l, &zoomed(G::Kitty), big, false).unwrap().pixels);
    // Another protocol now: its half blocks only.
    assert!(!stale_for(&l, &mode(G::Sixel), big, false).unwrap().pixels);

    // iTerm2 has no way to show a part of a picture: the part left is
    // cut from the pixels kept beside the escape and framed for its
    // cells (run 3, S4), 2 px a cell as encoded: never squeezed.
    let l = last(&page, 20, 8, mode(G::Iterm2));
    let s = stale_for(&l, &mode(G::Iterm2), big, false).unwrap();
    assert_eq!((s.rect, s.pixels), (Rect::new(2, 1, 20, 8), true));
    let s = stale_for(&l, &mode(G::Iterm2), small, false).unwrap();
    assert_eq!((s.rect, s.pixels), (small, true));
    let whole = iterm2_rgb(l.enc.escape.as_deref().unwrap());
    assert_eq!((whole.0, whole.1), (40, 16));
    let cut = l.enc.escape_for(&l.key, 10, 3).unwrap();
    let head = show(&cut[..cut.len().min(120)]);
    assert!(
        head.contains(";width=10;height=3;preserveAspectRatio=1;"),
        "{head}"
    );
    let (w, h, rgb) = iterm2_rgb(&cut);
    assert_eq!((w, h), (20, 6));
    for y in 0..6 {
        assert_eq!(
            rgb[y * 60..(y + 1) * 60],
            whole.2[y * 120..y * 120 + 60],
            "{y}"
        );
    }
    assert!(l.enc.escape_for(&l.key, 40, 16).is_none(), "never enlarged");
    // A picture too large to keep its pixels: its half blocks.
    let mut enc = encode(&page, &l.key);
    enc.pixels = None;
    let bare = LastPicture {
        enc: Arc::new(enc),
        ..l.clone()
    };
    let s = stale_for(&bare, &mode(G::Iterm2), small, false).unwrap();
    assert_eq!((s.rect, s.pixels), (small, false));
    assert!(bare.enc.escape_for(&bare.key, 10, 3).is_none());
    assert!(
        stale_for(&bare, &mode(G::Iterm2), big, false)
            .unwrap()
            .pixels
    );

    // Sixel is raw pixels: as it is when it fits, cut to the part left
    // otherwise (run 3, S4); only at the cell size it was made for.
    let l = last(&page, 20, 8, mode(G::Sixel));
    let s = stale_for(&l, &mode(G::Sixel), big, false).unwrap();
    assert_eq!((s.rect, s.pixels), (Rect::new(2, 1, 20, 8), true));
    let s = stale_for(&l, &mode(G::Sixel), small, false).unwrap();
    assert_eq!((s.rect, s.pixels), (small, true));
    // Made for another cell: its own pixels still (run 5, R5-5;
    // `a_sixel_made_for_another_cell_keeps_its_pixels`).
    assert!(stale_for(&l, &zoomed(G::Sixel), big, false).unwrap().pixels);
    assert!(
        stale_for(&l, &zoomed(G::Sixel), small, false)
            .unwrap()
            .pixels
    );
    let cut = l.enc.escape_for(&l.key, 10, 3).unwrap();
    let head = show(&cut[..cut.len().min(40)]);
    assert!(head.starts_with("␛P0;1;0q\"1;1;20;6#"), "{head}");
    let whole = sixel_pixels(l.enc.escape.as_deref().unwrap());
    let part = sixel_pixels(&cut);
    assert_eq!((whole.0, whole.1, part.0, part.1), (40, 16, 20, 6));
    for y in 0..6 {
        assert_eq!(
            part.2[y * 20..(y + 1) * 20],
            whole.2[y * 40..y * 40 + 20],
            "{y}"
        );
    }
    assert!(l.enc.escape_for(&l.key, 40, 16).is_none(), "never enlarged");

    // Half blocks stand in for half blocks; another depth does not.
    let l = last(&page, 4, 2, mode(G::Halfblocks));
    let s = stale_for(&l, &mode(G::Halfblocks), small, false).unwrap();
    assert_eq!((s.rect, s.pixels), (Rect::new(2, 1, 4, 2), false));
    let grey = ImageMode {
        depth: Depth::None,
        ..mode(G::Halfblocks)
    };
    assert!(stale_for(&l, &grey, small, false).is_none());
    assert!(stale_for(&l, &mode(G::Halfblocks), Rect::default(), false).is_none());
    // A header that is not where the encoder puts it is left alone.
    assert!(kitty::resized(b"\x1b_Ga=T;AAAA\x1b\\", (2, 1), (4, 2)).is_none());
}

/// The pixels of the PNG inside an iTerm2 escape: `(w, h, rgb)`.
fn iterm2_rgb(seq: &[u8]) -> (u32, u32, Vec<u8>) {
    use base64::Engine as _;
    let from = seq.iter().position(|b| *b == b':').unwrap() + 1;
    let to = seq.iter().rposition(|b| *b == 0x07).unwrap();
    let png = base64::engine::general_purpose::STANDARD
        .decode(&seq[from..to])
        .unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgb8();
    (img.width(), img.height(), img.into_raw())
}

/// What a Sixel DCS from [`sixel::encode`] paints: its size and every
/// pixel's colour in Sixel percent (`None`: not painted). Panics when it
/// paints, or runs, outside the size it declares.
fn sixel_pixels(seq: &[u8]) -> (usize, usize, Vec<Option<[usize; 3]>>) {
    let body = std::str::from_utf8(seq).unwrap();
    let body = body.strip_prefix("\x1bP0;1;0q\"1;1;").unwrap();
    let body = body.strip_suffix("\x1b\\").unwrap();
    let b = body.as_bytes();
    let num = |at: &mut usize| -> usize {
        let from = *at;
        while b.get(*at).is_some_and(u8::is_ascii_digit) {
            *at += 1;
        }
        body[from..*at].parse().unwrap()
    };
    let mut at = 0;
    let w = num(&mut at);
    at += 1;
    let h = num(&mut at);
    let mut px = vec![None; w * h];
    let mut palette = std::collections::HashMap::new();
    let (mut band, mut x, mut register) = (0usize, 0usize, 0usize);
    while at < b.len() {
        let c = b[at];
        at += 1;
        match c {
            b'#' => {
                let n = num(&mut at);
                if b.get(at) == Some(&b';') {
                    let mut v = [0usize; 4];
                    for slot in &mut v {
                        at += 1;
                        *slot = num(&mut at);
                    }
                    assert_eq!(v[0], 2, "RGB");
                    palette.insert(n, [v[1], v[2], v[3]]);
                } else {
                    register = n;
                }
            }
            b'$' => x = 0,
            b'-' => {
                band += 1;
                x = 0;
            }
            _ => {
                let (n, sixel) = if c == b'!' {
                    let n = num(&mut at);
                    at += 1;
                    (n, b[at - 1])
                } else {
                    (1, c)
                };
                assert!((b'?'..=b'~').contains(&sixel), "{sixel}");
                for _ in 0..n {
                    for bit in 0..6 {
                        if (sixel - b'?') >> bit & 1 == 1 {
                            let y = band * 6 + bit;
                            assert!(x < w && y < h, "({x}, {y}) is outside {w} × {h}");
                            px[y * w + x] = Some(palette[&register]);
                        }
                    }
                    x += 1;
                }
                assert!(x <= w, "a run past column {w}");
            }
        }
    }
    (w, h, px)
}

/// Run 3, S4: a Sixel cut to its top-left part paints exactly the pixels
/// the whole one painted there, in the same colours, and nothing outside
/// the part, wherever the cut falls (inside a band, inside a run). Bytes
/// that are not the encoder's are refused, never a panic.
#[test]
fn a_cropped_sixel_is_the_same_pixels_cut_off() {
    let (w, h) = (97u32, 53u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    let mut seed = 0x2545_f491u32;
    for y in 0..h {
        for x in 0..w {
            let px = if y < 20 {
                // A flat panel: long runs.
                [255, 255, 255]
            } else if x < 40 {
                [(x * 6) as u8, (y * 4) as u8, 90]
            } else {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                [seed as u8, (seed >> 8) as u8, (seed >> 16) as u8]
            };
            rgb.extend_from_slice(&px);
        }
    }
    let seq = sixel::encode(&rgb, w, h);
    let whole = sixel_pixels(&seq);
    assert!(whole.2.iter().all(Option::is_some));
    let cuts = [
        (97, 53),
        (96, 52),
        (40, 20),
        (41, 19),
        (1, 1),
        (97, 6),
        (3, 53),
        (64, 48),
    ];
    for (cw, ch) in cuts {
        let cut = sixel::cropped(&seq, cw, ch).expect("inside the picture");
        assert!(cut.len() <= seq.len() + 8, "{cw} × {ch}");
        let (pw, ph, px) = sixel_pixels(&cut);
        assert_eq!((pw, ph), (cw as usize, ch as usize));
        for y in 0..ph {
            for x in 0..pw {
                let want = whole.2[y * w as usize + x];
                assert_eq!(px[y * pw + x], want, "{cw} × {ch}: ({x}, {y})");
            }
        }
    }
    // Empty, or not inside it.
    for (cw, ch) in [(0, 5), (5, 0), (98, 53), (97, 54)] {
        assert!(sixel::cropped(&seq, cw, ch).is_none(), "{cw} × {ch}");
    }
    // Not what the encoder writes.
    let bad: [&[u8]; 6] = [
        b"",
        b"\x1bP0;1;0q",
        b"\x1b_Ga=T;AAAA\x1b\\",
        b"\x1bP0;1;0q\"1;1;4;4#0;2;0;0;0#0\x00\x1b\\",
        b"\x1bP0;1;0q\"1;1;4;4#0!99999999999~\x1b\\",
        b"\x1bP0;1;0q\"1;1;4;4#0!\x1b\\",
    ];
    for seq in bad {
        assert!(sixel::cropped(seq, 1, 1).is_none(), "{}", show(seq));
    }
    // Any truncation: refused or a picture, never a panic.
    for n in 0..seq.len().min(600) {
        let _ = sixel::cropped(&seq[..n], 4, 4);
    }
}

/// A Sixel inside tmux is whole bands only: tmux takes a picture to be
/// as tall as its bands, so a 13 px cell row sent as three bands (18 px)
/// would cover the row below the rect (the footer). Its last rows are
/// left to the half blocks; outside tmux every row is sent. The part of
/// an older picture cut for a smaller rect follows the same rule.
#[test]
fn a_sixel_inside_tmux_never_exceeds_its_rows() {
    assert_eq!(sixel::rows_shown(13, true), 12);
    assert_eq!(sixel::rows_shown(18, true), 18);
    assert_eq!(sixel::rows_shown(5, true), 5, "one band at least");
    assert_eq!(sixel::rows_shown(13, false), 13);
    let page = gradient();
    let cell = |tmux| ImageMode {
        cell: (6, 13),
        tmux,
        ..mode(G::Sixel)
    };
    for (tmux, rows, want) in [(true, 1u16, 12usize), (true, 5, 60), (false, 5, 65)] {
        let k = key(&page, 4, rows, cell(tmux));
        let enc = encode(&page, &k);
        let (w, h, px) = sixel_pixels(enc.escape.as_deref().unwrap());
        assert_eq!((w, h), (24, want), "tmux {tmux}, {rows} rows");
        assert!(px.iter().all(Option::is_some));
        // Its bands end inside the rect's pixels.
        assert!(h.div_ceil(6) * 6 <= usize::from(rows) * 13 || !tmux);
    }
    // Cut to 3 of its 5 rows: 39 px, of which 36 are whole bands.
    let k = key(&page, 4, 5, cell(true));
    let enc = encode(&page, &k);
    let cut = enc.escape_for(&k, 2, 3).unwrap();
    let (w, h, _) = sixel_pixels(&cut);
    assert_eq!((w, h), (12, 36));
}

/// R6, R11: an older picture's half blocks are its own cells, one for
/// one from its top-left corner (cut off, not resampled), and covering
/// one of them counts as covering the picture.
#[test]
fn clipped_half_blocks_are_the_old_cells_one_for_one() {
    let page = gradient();
    let l = last(&page, 4, 2, mode(G::Halfblocks));
    // A smaller rect: the top-left 3 × 1 cells.
    let rect = Rect::new(1, 1, 3, 1);
    let mut buf = Buffer::empty(Rect::new(0, 0, 12, 6));
    draw_clipped(&l.enc, (4, 2), rect, &mut buf);
    for dx in 0..3u16 {
        let src = l.enc.cells[usize::from(dx)];
        let cell = &buf[(1 + dx, 1)];
        assert_eq!((cell.fg, cell.bg), (src.fg, src.bg), "{dx}");
        assert_eq!(cell.symbol(), "▀");
    }
    assert_eq!(buf[(4, 1)].symbol(), " ", "cut off at the rect");
    assert_eq!(buf[(1, 2)].symbol(), " ");
    // A larger rect: the picture at its own size, nothing stretched.
    let rect = Rect::new(1, 1, 8, 4);
    let mut buf = Buffer::empty(Rect::new(0, 0, 12, 6));
    draw_clipped(&l.enc, (4, 2), rect, &mut buf);
    for dy in 0..2u16 {
        for dx in 0..4u16 {
            let src = l.enc.cells[usize::from(dy) * 4 + usize::from(dx)];
            let cell = &buf[(1 + dx, 1 + dy)];
            assert_eq!((cell.fg, cell.bg), (src.fg, src.bg), "{dx},{dy}");
        }
    }
    assert_eq!(buf[(0, 0)].symbol(), " ", "nothing outside the rect");
    assert_eq!(buf[(5, 1)].symbol(), " ", "nothing beside the picture");
    assert_eq!(buf[(1, 3)].symbol(), " ", "nothing below it");
    let stale = stale_for(&l, &mode(G::Halfblocks), rect, false).unwrap();
    assert_eq!(stale.rect, Rect::new(1, 1, 4, 2));
    let mut p = ImagePlacement {
        rect,
        key: key(&page, 8, 4, mode(G::Halfblocks)),
        source: rendered(page),
        ready: false,
        occluded: false,
        stale: Some(stale),
        under: 0,
        blank: false,
    };
    let store = ImageStore::default();
    mark_occluded(std::slice::from_mut(&mut p), &buf, &store);
    assert!(!p.occluded && p.wanted() && !p.spinning());
    // Beside the picture, inside the wanted rect: not over it.
    buf.set_string(8, 4, "x", ratatui::style::Style::default());
    mark_occluded(std::slice::from_mut(&mut p), &buf, &store);
    assert!(!p.occluded);
    buf.set_string(4, 2, "x", ratatui::style::Style::default());
    mark_occluded(std::slice::from_mut(&mut p), &buf, &store);
    assert!(p.occluded);
}

/// R6, R11: a page that is being rendered again for a narrower pane is
/// shown pixel for pixel, its left part, and the slice is cut out of the
/// source that way; a page that fits is shown as ever.
#[test]
fn a_page_awaiting_its_reflow_is_clipped_not_scaled() {
    let m = ImageMode {
        protocol: G::Kitty,
        cell: (10, 20),
        ..ImageMode::default()
    };
    // 900 px wide in a 60-column (600 px) pane: scaled it would be × ⅔.
    let scaled = page_view(900, 2000, (60, 10), &m, 3);
    assert_eq!((scaled.cols, scaled.rows, scaled.clip), (60, 10, None));
    assert_eq!(scaled.crop, (90, 300), "300 source px over 200 screen px");
    let v = page_clip(900, 2000, (60, 10), &m, 3);
    assert_eq!((v.cols, v.rows, v.clip), (60, 10, Some((0, 600))));
    assert_eq!(v.crop, (60, 200), "one source px a screen px");
    assert_eq!(v.total_rows, 100);
    let key = ImageKey {
        id: 7,
        cols: v.cols,
        rows: v.rows,
        mode: m,
        crop: Some(v.crop),
        clip: v.clip,
    };
    assert_eq!(target_px(&key), (600, 200), "the slice's own pixels");
    // It fits: no clip, the same view.
    assert_eq!(
        page_clip(500, 2000, (60, 10), &m, 3),
        page_view(500, 2000, (60, 10), &m, 3)
    );
    assert_eq!(
        page_clip(600, 2000, (60, 10), &m, 0),
        page_view(600, 2000, (60, 10), &m, 0)
    );
    // The cut itself: the left columns of the rows asked for.
    let mut rgba = Vec::new();
    for y in 0..3u8 {
        for x in 0..4u8 {
            rgba.extend_from_slice(&[x, y, 0, 255]);
        }
    }
    let page = PixelPage {
        id: 3,
        width: 4,
        height: 3,
        rgba,
        format: "HTML",
        source: (4, 3),
        text_not_drawn: false,
        page: None,
    };
    let c = crop(&page, 1, 2, Some((0, 2)));
    assert_eq!((c.width, c.height), (2, 2));
    assert_eq!(
        c.rgba,
        [0, 1, 0, 255, 1, 1, 0, 255, 0, 2, 0, 255, 1, 2, 0, 255]
    );
    // Out of range is clamped, never a panic.
    let c = crop(&page, 9, 9, Some((0, 99)));
    assert_eq!((c.width, c.height), (4, 1));
    let c = crop(&page, 0, 3, Some((0, 0)));
    assert_eq!((c.width, c.height, c.rgba.len()), (1, 3, 12));
}

/// Audit D5: under a dimming backdrop both halves of a `▀` are dimmed
/// the same way (the backdrop's foreground-only dim left every other
/// pixel row bright), only where the backdrop reached, and not at all
/// without colour.
#[test]
fn a_dimmed_picture_is_dimmed_in_both_halves() {
    use ratatui::style::Style;
    let mut store = ImageStore::default();
    let rect = Rect::new(1, 1, 2, 1);
    // `tiny`: red over blue, green over black.
    let p = placement(&mut store, rect, mode(G::Halfblocks));
    let enc = Arc::clone(store.get(&p.key).unwrap());
    let area = Rect::new(0, 0, 6, 3);
    let grey = Color::Rgb(80, 80, 80);
    let drawn = || {
        let mut buf = Buffer::empty(area);
        draw_cells(&enc, rect, &mut buf);
        let saved = save_half_blocks(std::slice::from_ref(&p), area, &buf);
        assert_eq!(saved.len(), 2);
        // What the backdrop does: every foreground to the border colour.
        buf.set_style(area, Style::default().fg(grey));
        (buf, saved)
    };
    let (mut buf, saved) = drawn();
    assert_eq!(
        (buf[(1, 1)].fg, buf[(1, 1)].bg),
        (grey, Color::Rgb(0, 0, 255)),
        "the stripes: top half grey, bottom half still bright"
    );
    let black = Color::Rgb(0, 0, 0);
    dim_half_blocks(&saved, &mut buf, black, Depth::TrueColor, false, |_| true);
    let cell = |buf: &Buffer, x: u16| (buf[(x, 1)].fg, buf[(x, 1)].bg);
    assert_eq!(
        cell(&buf, 1),
        (Color::Rgb(102, 0, 0), Color::Rgb(0, 0, 102)),
        "both halves 60 % towards the background"
    );
    assert_eq!(cell(&buf, 2), (Color::Rgb(0, 102, 0), black));
    assert_eq!(buf[(0, 0)].fg, grey, "nothing else is touched");
    // Only where the backdrop reached.
    let (mut buf, saved) = drawn();
    dim_half_blocks(&saved, &mut buf, black, Depth::TrueColor, false, |at| {
        at.x == 2
    });
    assert_eq!(cell(&buf, 1), (grey, Color::Rgb(0, 0, 255)));
    assert_eq!(cell(&buf, 2), (Color::Rgb(0, 102, 0), black));
    // A cell something else was drawn over is left alone.
    let (mut buf, saved) = drawn();
    buf.set_string(1, 1, "x", Style::default());
    dim_half_blocks(&saved, &mut buf, black, Depth::TrueColor, false, |_| true);
    assert_eq!(buf[(1, 1)].symbol(), "x");
    assert_eq!(buf[(1, 1)].bg, Color::Rgb(0, 0, 255));
    // The 256 cube stays in the cube; without colour nothing changes.
    let (mut buf, saved) = drawn();
    dim_half_blocks(&saved, &mut buf, black, Depth::C256, false, |_| true);
    assert!(matches!(
        cell(&buf, 1),
        (Color::Indexed(_), Color::Indexed(_))
    ));
    let (mut buf, saved) = drawn();
    dim_half_blocks(&saved, &mut buf, black, Depth::None, false, |_| true);
    assert_eq!(cell(&buf, 1), (grey, Color::Rgb(0, 0, 255)));
}

/// Audit D5: an overlay only takes the pixels of a picture its box
/// touches. A Sixel beside it stays, and is written again when the
/// backdrop changed the cells under it (the terminal erased it with
/// them); kitty pictures are not tied to their cells.
#[test]
fn only_pictures_an_overlay_covers_lose_their_pixels() {
    use ratatui::style::Style;
    let mut store = ImageStore::default();
    let area = Rect::new(0, 0, 20, 6);
    let rect = Rect::new(1, 1, 2, 1);
    let mut p = placement(&mut store, rect, mode(G::Sixel));
    let enc = Arc::clone(store.get(&p.key).unwrap());
    let mut buf = Buffer::empty(area);
    draw_cells(&enc, rect, &mut buf);
    let beside = [Rect::new(10, 0, 8, 4)];
    settle(std::slice::from_mut(&mut p), &beside, &buf, &store);
    assert!(!p.occluded);
    let clear = p.under;
    assert_ne!(clear, 0);
    let mut layer = layer::ImageLayer::default();
    let mut out = Vec::new();
    let sync = |layer: &mut layer::ImageLayer, p: &ImagePlacement, out: &mut Vec<u8>| {
        out.clear();
        layer
            .sync(area, std::slice::from_ref(p), &store, out)
            .unwrap()
    };
    assert!(sync(&mut layer, &p, &mut out));
    assert!(!sync(&mut layer, &p, &mut out), "written once");
    // The backdrop dims the cells under it: still not covered, but the
    // terminal rewrote those cells, so the picture is written again.
    let saved = save_half_blocks(std::slice::from_ref(&p), area, &buf);
    buf.set_style(area, Style::default().fg(Color::Rgb(80, 80, 80)));
    let black = Color::Rgb(0, 0, 0);
    dim_half_blocks(&saved, &mut buf, black, Depth::TrueColor, false, |_| true);
    settle(std::slice::from_mut(&mut p), &beside, &buf, &store);
    assert!(!p.occluded);
    assert_ne!(p.under, clear);
    assert!(sync(&mut layer, &p, &mut out));
    assert!(show(&out).contains("␛P0;1;0q"), "{}", show(&out));
    assert!(!sync(&mut layer, &p, &mut out));
    // The box touches it: no pixels, whatever its cells look like.
    let over = [Rect::new(2, 0, 8, 4)];
    settle(std::slice::from_mut(&mut p), &over, &buf, &store);
    assert!(p.occluded);
    assert_eq!(p.under, 0);
    assert!(!sync(&mut layer, &p, &mut out));
    assert_eq!(layer.shown(), 0);
    // Uncovered: back.
    settle(std::slice::from_mut(&mut p), &beside, &buf, &store);
    assert!(sync(&mut layer, &p, &mut out));
    // kitty keeps its picture whatever the cells under it do.
    let mut k = placement(&mut store, rect, mode(G::Kitty));
    settle(std::slice::from_mut(&mut k), &beside, &buf, &store);
    assert_eq!((k.occluded, k.under), (false, 0));
    // A toast drawn over a cell still covers (read from the frame).
    buf.set_string(1, 1, "x", Style::default());
    settle(std::slice::from_mut(&mut k), &[], &buf, &store);
    assert!(k.occluded);
}

#[test]
fn the_store_bounds_the_jobs_of_a_picture_and_stays_bounded() {
    let mut store = ImageStore::default();
    let page = tiny();
    let a = key(&page, 2, 1, mode(G::Halfblocks));
    let b = key(&page, 4, 2, mode(G::Halfblocks));
    let c = key(&page, 6, 3, mode(G::Halfblocks));
    assert!(store.can_start(&a));
    store.start(a);
    assert!(store.is_pending(page.id));
    // Run 3, S2: the size wanted now does not wait for the job of the
    // one before it; a third waits, and no key gets two jobs.
    assert!(!store.can_start(&a) && store.can_start(&b));
    store.start(b);
    assert!(!store.can_start(&b) && !store.can_start(&c));
    assert!(store.finish(b, Some(Arc::new(encode(&page, &b)))));
    assert!(store.get(&b).is_some() && store.is_pending(page.id));
    assert!(store.can_start(&c) && !store.can_start(&a));
    store.clear();
    store.start(a);
    // A result for a size nobody waits for is dropped.
    assert!(!store.finish(b, Some(Arc::new(encode(&page, &b)))));
    assert!(store.finish(a, Some(Arc::new(encode(&page, &a)))));
    assert!(!store.is_pending(page.id));
    assert!(store.get(&a).is_some() && store.get(&b).is_none());
    store.clear();
    assert_eq!(store.len(), 0);
    // A job that lands after a clear is dropped.
    store.start(a);
    store.clear();
    assert!(!store.finish(a, Some(Arc::new(encode(&page, &a)))));
    assert_eq!(store.len(), 0);
}

#[test]
fn encode_picks_the_protocol() {
    let page = tiny();
    for (p, prefix) in [
        (G::Kitty, &b"\x1b_G"[..]),
        (G::Iterm2, b"\x1b]1337"),
        (G::Sixel, b"\x1bP"),
    ] {
        let e = encode(&page, &key(&page, 2, 1, mode(p)));
        assert!(e.escape.as_deref().unwrap().starts_with(prefix), "{p:?}");
        assert_eq!(e.cells.len(), 2);
        assert_eq!(e.kitty_id.is_some(), p == G::Kitty);
    }
    let e = encode(&page, &key(&page, 2, 1, mode(G::Halfblocks)));
    assert!(e.escape.is_none());
    // A page whose buffer does not match its size draws background.
    let bad = PixelPage {
        rgba: vec![1, 2, 3],
        ..tiny()
    };
    let e = encode(&bad, &key(&bad, 2, 1, mode(G::Sixel)));
    assert_eq!(e.cells.len(), 2);
}

/// Set in the child process of [`ratatui_image_runs_tmux_only_when_allowed`].
#[cfg(feature = "render-ratatui-image")]
const TMUX_CHILD: &str = "HEXE_QA_TMUX_CHILD";

/// QA R3: `ratatui-image`'s picker runs `tmux set -p allow-passthrough on`
/// whenever it believes it is inside tmux. Run in a child process with
/// tmux in the environment (`TMUX`, `TERM=tmux-256color`) and a fake
/// `tmux` first on `PATH` that logs its arguments: without
/// `allow_tmux_passthrough` the builtin backend draws and the fake is
/// never called; with it, it is called (proving the fake is reached).
/// The child also keeps the developer's own tmux pane out of this test.
#[cfg(all(feature = "render-ratatui-image", unix))]
#[test]
fn ratatui_image_runs_tmux_only_when_allowed() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("calls.log");
    let fake = dir.path().join("tmux");
    std::fs::write(
        &fake,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "render_view::image::tests::tmux_child",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(TMUX_CHILD, &log)
        .env("TMUX", "/tmp/tmux-1000/default,1,0")
        .env("TERM", "tmux-256color")
        .env("PATH", path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
}

/// The child half of [`ratatui_image_runs_tmux_only_when_allowed`].
#[cfg(feature = "render-ratatui-image")]
#[test]
#[ignore = "run by ratatui_image_runs_tmux_only_when_allowed"]
fn tmux_child() {
    let Some(log) = std::env::var_os(TMUX_CHILD) else {
        return;
    };
    let log = std::path::PathBuf::from(log);
    let env = crate::render_view::graphics::GraphicsEnv::from_env();
    assert!(env.tmux(), "the child sees tmux");
    let page = tiny();
    // Not allowed: builtin draws, ratatui-image is never asked.
    let (backend, notice) = select(ImageBackend::RatatuiImage, true, true, false);
    assert_eq!(
        (backend, notice),
        (ImageBackend::Builtin, Some(NEEDS_PASSTHROUGH))
    );
    let m = ImageMode {
        backend,
        tmux: true,
        ..mode(G::Iterm2)
    };
    let e = encode(&page, &key(&page, 2, 1, m));
    assert!(e.proto.is_none() && e.escape.is_some());
    assert!(!log.exists(), "tmux was run without allow_tmux_passthrough");
    // Allowed: the picker is built (and runs tmux), stdio never queried.
    let (backend, _) = select(ImageBackend::RatatuiImage, true, true, true);
    let m = ImageMode {
        backend,
        tmux: true,
        ..mode(G::Halfblocks)
    };
    let e = encode(&page, &key(&page, 2, 1, m));
    assert!(e.proto.is_some());
    assert!(e.escape.is_none());
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(calls.trim(), "set -p allow-passthrough on");
}

/// kitty shown through placeholders, as inside tmux.
fn placeholders(tmux: bool) -> ImageMode {
    ImageMode {
        tmux,
        placeholders: true,
        ..mode(G::Kitty)
    }
}

/// Audit D4: the virtual placement (`U=1`) is byte-exact, each escape is
/// wrapped for tmux passthrough, and the size can still be rewritten.
#[test]
fn kitty_virtual_placements_are_byte_exact() {
    let p = tiny();
    let rgb = halfblocks::scaled_rgb(&p, 2, 2, [0, 0, 0]);
    assert_eq!(
        kitty::encode_virtual(&rgb, 2, 2, 3, 2, 42, false),
        b"\x1b_Ga=T,U=1,f=24,s=2,v=2,i=42,c=3,r=2,C=1,q=2,m=0;/wAAAP8AAAD/AAAA\x1b\\"
    );
    let wrapped = kitty::encode_virtual(&rgb, 2, 2, 3, 2, 42, true);
    assert_eq!(
        wrapped,
        b"\x1bPtmux;\x1b\x1b_Ga=T,U=1,f=24,s=2,v=2,i=42,c=3,r=2,C=1,q=2,m=0;/wAAAP8AAAD/AAAA\x1b\x1b\\\x1b\\"
    );
    let resized = kitty::resized(&wrapped, (3, 2), (6, 4)).unwrap();
    assert!(show(&resized).contains("a=T,U=1,f=24,s=2,v=2,i=42,c=6,r=4,C=1"));
    // A large picture: every chunk is its own passthrough string.
    let mut x = 0x2545_f491u32;
    let big: Vec<u8> = (0..64u32 * 64 * 3)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8
        })
        .collect();
    let out = kitty::encode_virtual(&big, 64, 64, 8, 4, 9, true);
    let s = show(&out);
    let chunks = s.matches("␛Ptmux;␛␛_G").count();
    assert!(chunks > 1, "{chunks}");
    assert_eq!(s.matches("␛␛\\␛\\").count(), chunks);
    assert_eq!(s.matches("U=1").count(), 1, "only the first chunk");
}

/// Audit D4: a placeholder cell is U+10EEEE with the row, column and
/// top-byte marks, one cell wide, and its foreground is the id's low byte
/// as an indexed colour the SGR writer leaves alone (16–255).
#[test]
fn placeholder_cells_carry_row_column_and_id() {
    use unicode_width::UnicodeWidthStr;
    assert_eq!(placeholder::DIACRITICS.len(), 297);
    assert_eq!(placeholder::DIACRITICS[0], '\u{305}');
    assert_eq!(placeholder::DIACRITICS[1], '\u{30d}');
    assert_eq!(placeholder::DIACRITICS[2], '\u{30e}');
    assert_eq!(placeholder::DIACRITICS[296], '\u{1d244}');
    let mut sorted = placeholder::DIACRITICS.to_vec();
    sorted.dedup();
    assert!(sorted.is_sorted() && sorted.len() == 297, "strictly rising");
    // The protocol's own example: id 42 + (2 << 24), row 1, column 0.
    let id = 42 + (2 << 24);
    assert_eq!(
        placeholder::symbol(1, 0, id).unwrap(),
        "\u{10EEEE}\u{30d}\u{305}\u{30e}"
    );
    assert_eq!(placeholder::fg(id), Color::Indexed(42));
    for n in 0..placeholder::MAX_SIDE {
        let s = placeholder::symbol(n, placeholder::MAX_SIDE - 1 - n, id).unwrap();
        assert_eq!(s.width(), 1, "{n}: {s:?}");
        assert!(placeholder::is(&s));
        // tmux keeps at most 21 bytes per cell.
        assert!(s.len() <= 21, "{n}");
    }
    assert!(placeholder::symbol(placeholder::MAX_SIDE, 0, id).is_none());
    assert!(placeholder::symbol(0, placeholder::MAX_SIDE, id).is_none());
    assert!(!placeholder::is("▀") && !placeholder::is(""));
    // Ids: low byte 16..=255, middle bytes zero, never the same twice in
    // a row of 1000.
    let ids: Vec<u32> = (0..1000).map(|_| placeholder::next_id()).collect();
    for id in &ids {
        assert!((16..=255).contains(&(id & 0xff)), "{id:#x}");
        assert_eq!(id & 0x00ff_ff00, 0, "{id:#x}");
        assert!(placeholder::symbol(0, 0, *id).is_some());
    }
    let unique: std::collections::HashSet<u32> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len());
}

/// Audit D4: with placeholders the frame's cells are the picture: the
/// grid is in the buffer with the id as foreground over the half blocks'
/// background, and the encoding is a virtual placement with that id.
#[test]
fn a_placeholder_picture_is_drawn_into_the_buffer() {
    let mut store = ImageStore::default();
    let rect = Rect::new(2, 1, 3, 2);
    let p = placement(&mut store, rect, placeholders(true));
    let enc = Arc::clone(store.get(&p.key).unwrap());
    let id = enc.kitty_id.unwrap();
    assert!(show(enc.escape.as_ref().unwrap()).starts_with(&format!(
        "␛Ptmux;␛␛_Ga=T,U=1,f=24,s=6,v=4,i={id},c=3,r=2,C=1,q=2"
    )));
    let mut buf = Buffer::empty(Rect::new(0, 0, 8, 4));
    draw_cells(&enc, rect, &mut buf);
    let half_bg = buf[(2, 1)].bg;
    draw_placeholders(&enc, &p.key.mode, rect, &mut buf);
    for dy in 0..2u16 {
        for dx in 0..3u16 {
            let cell = &buf[(2 + dx, 1 + dy)];
            assert_eq!(cell.symbol(), placeholder::symbol(dy, dx, id).unwrap());
            assert_eq!(cell.fg, placeholder::fg(id));
        }
    }
    assert_eq!(buf[(2, 1)].bg, half_bg, "the background stays");
    assert_eq!(buf[(1, 1)].symbol(), " ", "nothing outside the rect");
    assert_eq!(buf[(5, 1)].symbol(), " ");
    // Direct placement (no tmux): half blocks stay, no placeholder.
    let direct = placement(&mut store, rect, mode(G::Kitty));
    let enc = Arc::clone(store.get(&direct.key).unwrap());
    assert!(!show(enc.escape.as_ref().unwrap()).contains("U=1"));
    let mut buf = Buffer::empty(Rect::new(0, 0, 8, 4));
    draw_cells(&enc, rect, &mut buf);
    draw_placeholders(&enc, &direct.key.mode, rect, &mut buf);
    assert_eq!(buf[(2, 1)].symbol(), "▀");
    // Not for another protocol or backend, whatever the flag says.
    for m in [
        ImageMode {
            placeholders: true,
            ..mode(G::Sixel)
        },
        ImageMode {
            backend: ImageBackend::RatatuiImage,
            ..placeholders(true)
        },
    ] {
        assert!(!m.kitty_placeholders(), "{m:?}");
    }
}

/// Audit D4: the layer transmits a placeholder picture before the frame
/// (no cursor move: it has no place of its own), once, wherever its cells
/// are and whatever covers them; it is sent again for another size and
/// deleted by id when no frame shows it. The after-frame pass leaves it
/// alone.
#[test]
fn the_layer_transmits_virtual_pictures_and_deletes_them() {
    let mut store = ImageStore::default();
    let area = Rect::new(0, 0, 40, 10);
    let p = placement(&mut store, Rect::new(3, 2, 2, 1), placeholders(true));
    let id = store.get(&p.key).and_then(|e| e.kitty_id).unwrap();
    let gone = kitty::delete(id, true);
    assert_eq!(show(&gone), format!("␛Ptmux;␛␛_Ga=d,d=I,i={id},q=2␛␛\\␛\\"));
    let mut layer = layer::ImageLayer::default();
    let mut out = Vec::new();
    assert!(layer
        .sync_virtual(area, std::slice::from_ref(&p), &store, &mut out)
        .unwrap());
    let s = show(&out);
    assert!(s.starts_with("␛Ptmux;␛␛_Ga=T,U=1,"), "{s}");
    assert!(!s.contains("␛7") && !s.contains("␛["), "no cursor: {s}");
    assert_eq!(layer.virtuals(), 1);
    // The after-frame pass writes nothing for it.
    out.clear();
    assert!(!layer
        .sync(area, std::slice::from_ref(&p), &store, &mut out)
        .unwrap());
    assert!(out.is_empty() && layer.shown() == 0);
    // Moved, and partly covered: the cells moved, nothing is sent.
    let mut moved = p.clone();
    moved.rect = Rect::new(20, 5, 2, 1);
    moved.occluded = true;
    assert!(!layer
        .sync_virtual(area, std::slice::from_ref(&moved), &store, &mut out)
        .unwrap());
    assert!(out.is_empty());
    // Standing in after a shrink (run 3, S3): the virtual placement stays
    // the box the picture was made for (the terminal would squeeze the
    // picture into a smaller one); the frame holds the placeholder cells
    // of the part left, so nothing is sent.
    let stale = StalePicture {
        key: p.key,
        rect: Rect::new(3, 2, 1, 1),
        enc: Arc::clone(store.get(&p.key).unwrap()),
        pixels: true,
        cut: false,
        px: None,
    };
    let mut waiting = p.clone();
    waiting.key.cols = 1;
    waiting.key.rows = 1;
    waiting.ready = false;
    waiting.stale = Some(stale);
    assert!(!layer
        .sync_virtual(area, std::slice::from_ref(&waiting), &store, &mut out)
        .unwrap());
    assert!(out.is_empty(), "{}", show(&out));
    assert_eq!(layer.virtuals(), 1);
    let enc = Arc::clone(store.get(&p.key).unwrap());
    assert!(enc.escape_for(&p.key, 1, 1).is_none(), "no other box");
    // The window shrank with it (the screen was cleared): sent again as
    // it was made, its own 2 × 1 box and no source rectangle, same id.
    let shrunk = Rect::new(0, 0, 30, 10);
    assert!(layer
        .sync_virtual(shrunk, std::slice::from_ref(&waiting), &store, &mut out)
        .unwrap());
    let s = show(&out);
    assert!(s.starts_with(&show(&gone)), "{s}");
    assert!(s.contains("a=T,U=1,"), "{s}");
    assert!(s.contains(&format!("i={id},c=2,r=1,C=1")), "{s}");
    assert!(!s.contains(",w=") && !s.contains(",h="), "{s}");
    out.clear();
    assert!(!layer
        .sync_virtual(shrunk, std::slice::from_ref(&waiting), &store, &mut out)
        .unwrap());
    // Gone (pane closed): deleted by id.
    let area = shrunk;
    assert!(layer.sync_virtual(area, &[], &store, &mut out).unwrap());
    assert_eq!(out, gone);
    assert_eq!(layer.virtuals(), 0);
    // A reset (screen cleared) deletes it too; the next frame sends it.
    layer
        .sync_virtual(area, std::slice::from_ref(&p), &store, &mut out)
        .unwrap();
    out.clear();
    assert!(layer.reset(&mut out).unwrap());
    assert_eq!(out, gone);
    out.clear();
    assert!(layer
        .sync_virtual(area, std::slice::from_ref(&p), &store, &mut out)
        .unwrap());
    assert!(show(&out).contains("a=T,U=1"));
    // A direct kitty picture is not this pass's business.
    let direct = placement(&mut store, Rect::new(3, 2, 2, 1), mode(G::Kitty));
    let mut layer = layer::ImageLayer::default();
    out.clear();
    assert!(!layer
        .sync_virtual(area, std::slice::from_ref(&direct), &store, &mut out)
        .unwrap());
    assert!(out.is_empty());
}

/// Audit D4: placeholder cells are "the picture's cells" for covering and
/// dimming: an overlay cell over them marks the placement covered, and a
/// backdrop that recolours every foreground gives them their id back.
#[test]
fn placeholder_cells_survive_a_backdrop_and_show_what_covers_them() {
    use ratatui::style::Style;
    let mut store = ImageStore::default();
    let rect = Rect::new(1, 1, 2, 1);
    let p = placement(&mut store, rect, placeholders(true));
    let enc = Arc::clone(store.get(&p.key).unwrap());
    let id = enc.kitty_id.unwrap();
    let area = Rect::new(0, 0, 6, 3);
    let mut buf = Buffer::empty(area);
    draw_cells(&enc, rect, &mut buf);
    draw_placeholders(&enc, &p.key.mode, rect, &mut buf);
    let mut ps = [p.clone()];
    mark_occluded(&mut ps, &buf, &store);
    assert!(!ps[0].occluded, "its own cells do not cover it");
    let bg = [buf[(1, 1)].bg, buf[(2, 1)].bg];
    let saved = save_half_blocks(&ps, area, &buf);
    assert_eq!(saved.len(), 2);
    buf.set_style(area, Style::default().fg(Color::Rgb(80, 80, 80)));
    assert_ne!(
        buf[(1, 1)].fg,
        placeholder::fg(id),
        "the backdrop took the id"
    );
    for depth in [Depth::TrueColor, Depth::None] {
        let mut dimmed = buf.clone();
        let black = Color::Rgb(0, 0, 0);
        dim_half_blocks(&saved, &mut dimmed, black, depth, false, |_| true);
        for (x, bg) in [1, 2].into_iter().zip(bg) {
            assert_eq!(dimmed[(x, 1)].fg, placeholder::fg(id), "{depth:?}");
            assert_eq!(dimmed[(x, 1)].bg, bg);
            assert!(placeholder::is(dimmed[(x, 1)].symbol()));
        }
    }
    // A toast over one cell.
    buf[(2, 1)].set_symbol("x");
    mark_occluded(&mut ps, &buf, &store);
    assert!(ps[0].occluded);
}

/// Renderer audit run 4, R4-1: a stand-in whose part is too large to cut
/// in the draw step (a 4K page: more than [`sixel::CROP_MAX_BYTES`] of
/// Sixel) is cut on the blocking pool ([`cut`]) instead of falling back to
/// half blocks. Until the part lands its cells are blank (the old pixels
/// the terminal shows there stay; nothing blurred is drawn) and the layer
/// keeps the old picture's cells in the waiting rect, erasing only the
/// cells the picture left; then the part is written at the rect, never
/// past it.
#[test]
fn a_large_stand_in_is_cut_off_the_ui_thread_with_no_half_block_frame() {
    let page = gradient();
    let m = mode(G::Sixel);
    let mut l = last(&page, 20, 8, m);
    let small_escape = l.enc.escape.clone().unwrap();
    // The same picture, its escape padded past the draw step's limit
    // (`$` returns to the band's start: the same pixels).
    let mut big = encode(&page, &l.key);
    let mut padded = small_escape[..small_escape.len() - 2].to_vec();
    padded.extend(std::iter::repeat_n(b'$', sixel::CROP_MAX_BYTES));
    padded.extend_from_slice(b"\x1b\\");
    big.escape = Some(padded);
    l.enc = Arc::new(big);
    let old = Rect::new(2, 1, 20, 8);
    let small = Rect::new(2, 1, 10, 3);
    let mut s = stale_for(&l, &m, small, false).unwrap();
    assert!(!s.pixels && s.cut, "too large to cut now: cut later");
    assert!(l.enc.escape_for(&l.key, 10, 3).is_none());
    // The frame waiting for it: blank cells, a cut job wanted.
    let mut store = ImageStore::default();
    resolve_cut(&mut s, &store);
    let mut buf = Buffer::empty(Rect::new(0, 0, 30, 12));
    buf.set_string(0, 0, "▀".repeat(30), ratatui::style::Style::default());
    assert!(draw_stale(&s, false, &mut buf));
    assert!(small.positions().all(|at| buf[at].symbol() == " "));
    let waiting = ImagePlacement {
        rect: small,
        key: key(&page, 10, 3, m),
        source: rendered(page.clone()),
        ready: false,
        occluded: false,
        stale: Some(s.clone()),
        under: 0,
        blank: true,
    };
    let part = waiting.part_wanted().expect("a cut job");
    assert_eq!(part, s.part_key());
    assert!(store.can_start_part(&part));
    store.start_part(part);
    assert!(!store.can_start_part(&part), "one job a part");

    // The old picture was on screen at `old`: the layer keeps the cells
    // of the waiting rect, erases the rest, writes nothing yet.
    let mut layer = layer::ImageLayer::default();
    let screen = Rect::new(0, 0, 30, 12);
    let whole = ImagePlacement {
        rect: old,
        key: l.key,
        source: rendered(page.clone()),
        ready: true,
        occluded: false,
        stale: None,
        under: 0,
        blank: true,
    };
    let mut held = ImageStore::default();
    held.start(l.key);
    assert!(held.finish(l.key, Some(Arc::clone(&l.enc))));
    let mut out = Vec::new();
    assert!(layer
        .sync(screen, std::slice::from_ref(&whole), &held, &mut out)
        .unwrap());
    out.clear();
    layer
        .sync(screen, std::slice::from_ref(&waiting), &store, &mut out)
        .unwrap();
    assert!(out.is_empty(), "nothing to write yet");
    let repaint = layer.take_repaint();
    let erased: usize = repaint.iter().map(|r| r.area() as usize).sum();
    assert_eq!(erased, (old.area() - small.area()) as usize);
    assert!(repaint
        .iter()
        .all(|r| !r.intersects(small) && old.contains(r.as_position())));

    // The job: the same bytes the draw step cuts from the short escape.
    let bytes = cut(&l.enc, &part).expect("cut");
    assert_eq!(
        sixel::cropped(&small_escape, 20, 6).as_deref(),
        Some(bytes.as_slice())
    );
    assert!(store.finish_part(part, Some(Arc::new(bytes.clone()))));
    resolve_cut(&mut s, &store);
    assert!(s.pixels && s.cut);
    let landed = ImagePlacement {
        stale: Some(s.clone()),
        ..waiting.clone()
    };
    assert!(landed.part_wanted().is_none());
    out.clear();
    assert!(layer
        .sync(screen, std::slice::from_ref(&landed), &store, &mut out)
        .unwrap());
    let wire = show(&out);
    assert!(wire.starts_with("␛7␛[2;3H␛P0;1;0q\"1;1;20;6"), "{wire:.60}");
    assert_eq!(out.len(), bytes.len() + "\x1b7\x1b[2;3H\x1b8".len());
    // Written once.
    out.clear();
    assert!(!layer
        .sync(screen, std::slice::from_ref(&landed), &store, &mut out)
        .unwrap());

    // Parts count in the budget and go with a clear; a failed cut leaves
    // the stand-in to its half blocks.
    store.clear();
    assert!(store.part(&part).is_none());
    store.start_part(part);
    assert!(store.finish_part(part, None));
    let mut s = stale_for(&l, &m, small, false).unwrap();
    resolve_cut(&mut s, &store);
    assert!(!s.cut && !s.pixels);
    // Another cell size: raw Sixel pixels never stand in.
    let zoomed = ImageMode { cell: (4, 4), ..m };
    let s = stale_for(&l, &zoomed, small, false).unwrap();
    assert!(!s.cut && !s.pixels);
}

/// Run 4, R4-1 on iTerm2: a part above [`CUT_PIXELS`] is framed again
/// from the pixels kept, off the UI thread, for its own cells.
#[test]
fn a_large_iterm2_part_is_framed_off_the_ui_thread() {
    let m = ImageMode {
        cell: (32, 32),
        ..mode(G::Iterm2)
    };
    let page = gradient();
    let k = key(&page, 40, 40, m);
    assert_eq!(target_px(&k), (1280, 1280));
    let enc = Encoded {
        cells: vec![HalfCell {
            symbol: '▀',
            fg: Color::Reset,
            bg: Color::Reset,
        }],
        escape: Some(b"\x1b]1337;File=inline=1:AAAA\x07".to_vec()),
        kitty_id: None,
        pixels: Some(Pixels {
            w: 1280,
            h: 1280,
            rgb: vec![200; 1280 * 1280 * 3],
        }),
        #[cfg(feature = "render-ratatui-image")]
        proto: None,
    };
    let l = LastPicture {
        key: k,
        enc: Arc::new(enc),
        source: rendered(page),
        page: false,
    };
    let s = stale_for(&l, &m, Rect::new(0, 0, 35, 35), false).unwrap();
    assert!(!s.pixels && s.cut, "1.25 Mpx: cut later");
    let bytes = cut(&l.enc, &s.part_key()).expect("framed");
    let head = show(&bytes[..120]);
    assert!(head.contains(";width=35;height=35;"), "{head}");
    let (w, h, _) = iterm2_rgb(&bytes);
    assert_eq!((w, h), (1120, 1120));
    // Without the pixels there is nothing to cut.
    let bare = Encoded {
        pixels: None,
        cells: l.enc.cells.clone(),
        escape: l.enc.escape.clone(),
        kitty_id: None,
        #[cfg(feature = "render-ratatui-image")]
        proto: None,
    };
    assert!(!bare.can_cut(&k, 35, 35) && cut(&bare, &s.part_key()).is_none());
}

/// Renderer audit run 4, R4-6: after a font zoom WezTerm sized an iTerm2
/// picture made for the old cell by its width and ran it a row past its
/// rect. Until the cell is measured again the layer writes iTerm2
/// pictures to fill their cells exactly (stretched a little, never past
/// them); otherwise the aspect is kept as before. Other protocols are
/// left alone.
#[test]
fn while_the_cell_is_measured_again_iterm2_fills_its_cells_exactly() {
    let screen = Rect::new(0, 0, 20, 10);
    for (exact, want) in [
        (true, "preserveAspectRatio=0"),
        (false, "preserveAspectRatio=1"),
    ] {
        let mut store = ImageStore::default();
        let p = placement(&mut store, Rect::new(1, 1, 4, 2), mode(G::Iterm2));
        let mut layer = layer::ImageLayer::default();
        layer.set_exact_box(exact);
        let mut out = Vec::new();
        assert!(layer
            .sync(screen, std::slice::from_ref(&p), &store, &mut out)
            .unwrap());
        let wire = show(&out);
        assert!(
            wire.contains(&format!(";width=4;height=2;{want};")),
            "{wire:.120}"
        );
    }
    // A stand-in made for another cell than the one now: exact too, once
    // the measurement is over.
    let mut store = ImageStore::default();
    let p = placement(&mut store, Rect::new(1, 1, 4, 2), mode(G::Iterm2));
    let zoomed = ImagePlacement {
        key: ImageKey {
            mode: ImageMode {
                cell: (3, 3),
                ..p.key.mode
            },
            ..p.key
        },
        ready: false,
        stale: Some(StalePicture {
            key: p.key,
            rect: p.rect,
            enc: Arc::clone(store.get(&p.key).unwrap()),
            pixels: true,
            cut: false,
            px: None,
        }),
        ..p.clone()
    };
    for (q, want) in [(&zoomed, "=0;"), (&p, "=1;")] {
        let mut layer = layer::ImageLayer::default();
        let mut out = Vec::new();
        layer
            .sync(screen, std::slice::from_ref(q), &store, &mut out)
            .unwrap();
        let wire = show(&out);
        assert!(
            wire.contains(&format!("preserveAspectRatio{want}")),
            "{wire:.120}"
        );
    }
    let mut store = ImageStore::default();
    let p = placement(&mut store, Rect::new(1, 1, 4, 2), mode(G::Sixel));
    let mut layer = layer::ImageLayer::default();
    layer.set_exact_box(true);
    let mut out = Vec::new();
    layer
        .sync(screen, std::slice::from_ref(&p), &store, &mut out)
        .unwrap();
    let enc = store.get(&p.key).unwrap();
    assert!(out.ends_with(&[enc.escape.as_deref().unwrap(), b"\x1b8"].concat()));
    assert!(iterm2::exact_box(b"\x1b]1337;File=inline=1:AAAA\x07").is_none());
}
/// Renderer audit run 5, R5-2: once the new cell is measured, a picture
/// is re-rendered and its old encoding stands in meanwhile under its own
/// key (a pending render), so the placement alone does not say it was
/// made for another cell. The layer knows the cell now and writes such
/// an iTerm2 picture to fill its cells exactly; one made for this cell
/// keeps its aspect.
#[test]
fn an_iterm2_picture_made_for_another_cell_fills_its_cells_exactly() {
    let screen = Rect::new(0, 0, 20, 10);
    for (now, want) in [((3, 3), "=0;"), ((2, 2), "=1;")] {
        let mut store = ImageStore::default();
        let p = placement(&mut store, Rect::new(1, 1, 4, 2), mode(G::Iterm2));
        // A pending render's stand-in: the placement carries its key.
        let pending = ImagePlacement {
            ready: false,
            stale: Some(StalePicture {
                key: p.key,
                rect: p.rect,
                enc: Arc::clone(store.get(&p.key).unwrap()),
                pixels: true,
                cut: false,
                px: None,
            }),
            ..p.clone()
        };
        let mut layer = layer::ImageLayer::default();
        layer.set_cell(now);
        let mut out = Vec::new();
        assert!(layer
            .sync(screen, std::slice::from_ref(&pending), &store, &mut out)
            .unwrap());
        let wire = show(&out);
        assert!(
            wire.contains(&format!("preserveAspectRatio{want}")),
            "{now:?}: {wire:.120}"
        );
    }
}
/// Renderer audit run 5, R5-5: after a cell-size change (foot's output
/// scale, an xterm font zoom) a Sixel stood in as blurred half blocks
/// until the new render landed. A Sixel is raw pixels, so its old
/// encoding is written again at its own pixel size: over as many of the
/// new cells as those pixels take, cut to the rect where it does not fit.
/// The cells under it are blank, never its half blocks (laid out on the
/// old cell's grid).
#[test]
fn a_sixel_made_for_another_cell_keeps_its_pixels() {
    let page = gradient();
    // 20 × 8 cells of 2 × 2 px: a 40 × 16 px picture.
    let l = last(&page, 20, 8, mode(G::Sixel));
    let cell = |c| ImageMode {
        cell: c,
        ..mode(G::Sixel)
    };
    // Larger cells (4 × 4): 10 × 4 of them hold all its pixels.
    let big = Rect::new(2, 1, 40, 20);
    let s = stale_for(&l, &cell((4, 4)), big, false).unwrap();
    assert_eq!(
        (s.rect, s.pixels, s.px),
        (Rect::new(2, 1, 10, 4), true, Some((40, 16)))
    );
    assert!(
        matches!(s.escape(), Some(std::borrow::Cow::Borrowed(_))),
        "as it is"
    );
    // Centred pictures stay centred.
    let s = stale_for(&l, &cell((4, 4)), big, true).unwrap();
    assert_eq!(s.rect, centre(big, 10, 4));
    // A cell that does not divide its pixels: rounded up, the last cell
    // partly covered (3 × 5: 14 × 4 cells for 40 × 16 px).
    let s = stale_for(&l, &cell((3, 5)), big, false).unwrap();
    assert_eq!((s.rect.width, s.rect.height, s.px), (14, 4, Some((40, 16))));
    // Smaller cells in a smaller rect: cut to the rect's pixels.
    let small = Rect::new(2, 1, 10, 3);
    let s = stale_for(&l, &cell((1, 1)), small, false).unwrap();
    assert_eq!((s.rect, s.pixels, s.px), (small, true, Some((10, 3))));
    let cut = s.escape().unwrap();
    let part = sixel_pixels(&cut);
    let whole = sixel_pixels(l.enc.escape.as_deref().unwrap());
    assert_eq!((part.0, part.1), (10, 3));
    for y in 0..3 {
        assert_eq!(
            part.2[y * 10..(y + 1) * 10],
            whole.2[y * 40..y * 40 + 10],
            "{y}"
        );
    }
    // Drawn: blank cells, never the old half blocks.
    let mut buf = marked();
    assert!(draw_stale(&s, false, &mut buf));
    assert!(s.rect.positions().all(|at| buf[at].symbol() == " "));
    // Too large to cut in passing: no pixels, and still no half blocks
    // (the page's background until the new render lands).
    let mut enc = encode(&page, &l.key);
    enc.escape = Some(vec![b'x'; sixel::CROP_MAX_BYTES + 1]);
    let huge = LastPicture {
        enc: Arc::new(enc),
        ..l.clone()
    };
    let s = stale_for(&huge, &cell((1, 1)), small, false).unwrap();
    assert!(!s.pixels && !s.cut);
    let mut buf = marked();
    assert!(draw_stale(&s, false, &mut buf));
    assert!(s.rect.positions().all(|at| buf[at].symbol() == " "));

    // The layer writes it at the rect's corner, under its own key.
    let mut store = ImageStore::default();
    let p = ImagePlacement {
        rect: big,
        key: ImageKey {
            mode: cell((4, 4)),
            ..l.key
        },
        source: l.source.clone(),
        ready: false,
        occluded: false,
        stale: stale_for(&l, &cell((4, 4)), big, false),
        under: 0,
        blank: true,
    };
    store.start(p.key);
    let mut layer = layer::ImageLayer::default();
    let mut out = Vec::new();
    assert!(layer
        .sync(
            Rect::new(0, 0, 50, 25),
            std::slice::from_ref(&p),
            &store,
            &mut out
        )
        .unwrap());
    assert!(out.starts_with(b"\x1b7\x1b[2;3H"), "{}", show(&out[..20]));
    assert!(out.ends_with(&[l.enc.escape.as_deref().unwrap(), b"\x1b8"].concat()));
}

/// A buffer whose every cell holds `X`.
fn marked() -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, 50, 25));
    for at in buf.area.positions() {
        buf[at].set_char('X');
    }
    buf
}
