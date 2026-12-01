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

#[test]
fn iterm2_frames_a_png_of_the_picture() {
    use base64::Engine as _;
    let p = tiny();
    let rgb = halfblocks::scaled_rgb(&p, 2, 2, [0, 0, 0]);
    let out = iterm2::encode(&rgb, 2, 2, 3, 1, false).unwrap();
    let png = iterm2::png(&rgb, 2, 2).unwrap();
    let mut want = format!(
        "\x1b]1337;File=inline=1;size={};width=3;height=1;preserveAspectRatio=0;doNotMoveCursor=1:",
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
        "␛P0;1;0q\"1;1;2;2#0;2;0;0;0#5;2;0;0;100#30;2;0;100;0#180;2;100;0;0\
         #180@?$#30?@$#5A?$#0?A␛\\"
    );
}

#[test]
fn sixel_bands_and_runs() {
    // 10 × 7 of one colour: a run-length row in band one, a second band
    // for the seventh row, no band separator after the last.
    let rgb = vec![255u8; 10 * 7 * 3];
    let s = show(&sixel::encode(&rgb, 10, 7));
    assert_eq!(
        s,
        "␛P0;1;0q\"1;1;10;7#215;2;100;100;100#215!10~-#215!10@␛\\"
    );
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
    }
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

#[test]
fn the_store_runs_one_job_per_picture_and_stays_bounded() {
    let mut store = ImageStore::default();
    let page = tiny();
    let a = key(&page, 2, 1, mode(G::Halfblocks));
    let b = key(&page, 4, 2, mode(G::Halfblocks));
    store.start(a);
    assert!(store.is_pending(page.id));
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
