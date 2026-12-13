//! UX R3 fix-now requests 1 to 5 (docs/ux/render.md §8): footer cuts and
//! its protocol button, the Scaling spinner, the SVG text note, header
//! capitals.

use super::*;

fn page_640() -> hexe_core::render::PixelPage {
    hexe_core::render::PixelPage {
        id: 7,
        width: 1,
        height: 1,
        rgba: vec![0; 4],
        format: "PNG",
        source: (640, 480),
        text_not_drawn: false,
        page: None,
    }
}

/// Request 1: the footer drops whole parts (backend, then protocol, then
/// format), never cutting inside one; at Recast 80×24 (37 cells) and at
/// 20.
#[test]
fn the_picture_footer_drops_whole_parts() {
    use super::super::draw::picture_footer;
    let page = page_640();
    let mode = image::ImageMode::default();
    let full = |c| {
        let (l, t) = picture_footer(&page, &mode, None, c);
        match t {
            Some(t) => format!("{l} · {t}"),
            None => l,
        }
    };
    let all = [
        "PNG · 640 × 480 px · builtin · halfblocks ▸",
        "PNG · 640 × 480 px · halfblocks ▸",
        "PNG · 640 × 480 px",
        "640 × 480 px",
        "",
    ];
    assert_eq!(full(80), all[0]);
    assert_eq!(full(37), all[1]);
    assert_eq!(full(20), all[2]);
    assert_eq!(full(17), all[3]);
    assert_eq!(full(5), all[4]);
    for cols in 0..60u16 {
        let s = full(cols);
        assert!(s.chars().count() <= usize::from(cols), "{cols}: {s}");
        assert!(all.contains(&s.as_str()), "{cols}: {s}");
    }
}

/// Audit D4: the footer names what really draws. Half blocks because tmux
/// lets no picture through say so; kitty through placeholder cells is
/// `kitty placeholders`. Run 3, S8: in a narrow footer the reason stays
/// while the backend, the word `tmux`, the protocol's name and then the
/// format go; it is dropped only when it does not fit beside the size.
#[test]
fn the_picture_footer_names_the_protocol_that_draws() {
    use super::super::draw::picture_footer;
    use crate::render_view::graphics::PASSTHROUGH_OFF;
    let page = page_640();
    let mode = image::ImageMode::default();
    let full = |mode: &image::ImageMode, why, c| {
        let (l, t) = picture_footer(&page, mode, why, c);
        match t {
            Some(t) => format!("{l} · {t}"),
            None => l,
        }
    };
    let off = Some(PASSTHROUGH_OFF);
    let all = [
        "PNG · 640 × 480 px · builtin · halfblocks · tmux passthrough off ▸",
        "PNG · 640 × 480 px · halfblocks · tmux passthrough off ▸",
        "PNG · 640 × 480 px · halfblocks · passthrough off ▸",
        "PNG · 640 × 480 px · passthrough off ▸",
        "640 × 480 px · passthrough off ▸",
        "PNG · 640 × 480 px",
        "640 × 480 px",
        "",
    ];
    for (cols, want) in [
        (80, 0),
        (66, 0),
        (65, 1),
        (56, 1),
        (55, 2),
        (51, 2),
        (50, 3),
        (38, 3),
        (37, 4),
        (32, 4),
        (31, 5),
        (18, 5),
        (17, 6),
        (11, 7),
    ] {
        assert_eq!(full(&mode, off, cols), all[want], "{cols}");
    }
    for cols in 0..90u16 {
        let s = full(&mode, off, cols);
        assert!(s.chars().count() <= usize::from(cols), "{cols}: {s}");
        assert!(all.contains(&s.as_str()), "{cols}: {s}");
    }
    let kitty = image::ImageMode {
        protocol: hexe_core::render::GraphicsProtocol::Kitty,
        tmux: true,
        ..image::ImageMode::default()
    };
    assert_eq!(
        full(&kitty, None, 80),
        "PNG · 640 × 480 px · builtin · kitty ▸",
        "placed directly"
    );
    let cells = image::ImageMode {
        placeholders: true,
        ..kitty
    };
    assert_eq!(
        full(&cells, None, 80),
        "PNG · 640 × 480 px · builtin · kitty placeholders ▸"
    );
    assert_eq!(
        full(&cells, None, 41),
        "PNG · 640 × 480 px · kitty placeholders ▸"
    );
}

/// Request 2: the footer's `backend · protocol ▸` is a button for Next
/// render image protocol (the palette's Action).
#[test]
fn the_footer_protocol_part_is_a_button() {
    let p = picture_pane(picture(24, 12));
    let store = image::ImageStore::default();
    let (screen, hits) = draw_with(
        &p,
        image::ImageCx {
            store: Some(&store),
            ..Default::default()
        },
    );
    let row = screen.lines().nth(14).unwrap_or_default();
    let col = row.find("builtin · halfblocks ▸").expect(row);
    let x = u16::try_from(row[..col].chars().count()).unwrap();
    let want = crate::hit::HitTarget::Button(Box::new(crate::action::Action::Render(
        RenderCmd::NextImageProtocol,
    )));
    assert_eq!(hits.hit(x, 14), Some(&want), "{screen}");
    assert_eq!(hits.hit(x + 21, 14), Some(&want));
    assert_ne!(hits.hit(17, 14), Some(&want), "PNG is not the button");
}

/// Request 3: `Scaling the picture…` spins like Pending, only while a
/// shown placement is not ready.
#[test]
fn the_scaling_spinner_ticks_only_while_waiting() {
    let t0 = Instant::now();
    let mut c = image::ScalingClock::default();
    assert_eq!(c.deadline(), None);
    c.drawn(true, t0);
    assert_eq!(c.deadline(), Some(t0 + SPIN));
    assert!(!c.tick(t0));
    assert!(c.tick(t0 + SPIN * 3));
    assert_eq!(c.frame(), 3);
    // Still waiting on the next frame: the clock keeps running.
    c.drawn(true, t0 + SPIN * 3);
    assert_eq!(c.deadline(), Some(t0 + SPIN * 4));
    c.drawn(false, t0 + SPIN * 4);
    assert_eq!(c.deadline(), None, "ready: no ticks");
    let cx = image::ImageCx {
        spin: 3,
        ..Default::default()
    };
    assert_eq!(cx.spinner(), SPINNER[3]);
}

/// Request 4: an SVG with text says it is not drawn and names the source
/// view's key; a shapes-only SVG does not.
#[test]
fn svg_text_gets_a_note_and_shapes_do_not() {
    let svg = |text: bool| {
        let mut r = (*picture(4, 4)).clone();
        r.category = Category::Svg;
        if let RenderOutput::Pixels(p) = &mut r.output {
            p.text_not_drawn = text;
            p.format = "SVG";
        }
        picture_pane(Arc::new(r))
    };
    let store = image::ImageStore::default();
    let cx = || image::ImageCx {
        store: Some(&store),
        ..Default::default()
    };
    let (screen, _) = draw_with(&svg(true), cx());
    assert!(
        screen.contains("SVG text isn't drawn (no fonts) · Alt+N shows"),
        "{screen}"
    );
    let (screen, _) = draw_with(&svg(false), cx());
    assert!(!screen.contains("SVG text"), "{screen}");
}

/// Request 5: the category is capitalised at the start of the header,
/// also in Failed headers.
#[test]
fn the_header_capitalises_the_category() {
    // The header row of the pane (row 3), from its first cell.
    let header = |screen: &str| {
        screen
            .lines()
            .nth(3)
            .unwrap_or_default()
            .trim_start()
            .to_owned()
    };
    let (screen, _) = draw(&picture_pane(picture(3, 2)));
    assert!(header(&screen).starts_with("Image · Image ▸"), "{screen}");
    let msg = png_response(1, 1);
    let mut p = pending_pane(&msg);
    answer(
        &mut p,
        Err(RenderFailure {
            category: Some(Category::RasterImage),
            message: "image is corrupt or cut short".into(),
            alternatives: vec![(TEXT_ID, "Decoded body")],
            renderer: None,
        }),
    );
    let (screen, _) = draw(&p);
    assert!(header(&screen).starts_with("Image "), "{screen}");
}

/// Renderer audit run 3, S8: a page drawn as half blocks because tmux lets
/// no picture through still says why in a narrow pane. At 60 columns the
/// format goes, at 40 the size too; the request counter and `passthrough
/// off` stay, whole, and the protocol button is the reason.
#[test]
fn snapshot_footer_passthrough_off_in_narrow_panes() {
    use crate::render_view::graphics::PASSTHROUGH_OFF;
    use hexe_core::render::PageInfo;
    let info = PageInfo {
        blocked: 12,
        full_height: 400,
        ..PageInfo::default()
    };
    let page = hexe_core::render::PixelPage {
        id: 78,
        width: 470,
        height: 400,
        rgba: vec![255; 470 * 400 * 4],
        format: "HTML",
        source: (470, 400),
        text_not_drawn: false,
        page: Some(info),
    };
    let r = Arc::new(Rendered {
        category: Category::Html,
        renderer: "html.chromium",
        renderer_name: "Chromium",
        output: RenderOutput::Pixels(page),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![("html.chromium", "Chromium"), (TEXT_ID, "Decoded body")],
        decoded_len: 100,
        width: None,
    });
    let p = picture_pane(r);
    // No store: the picture's place says its size; the footer is drawn.
    let images = image::ImageCx {
        why: Some(PASSTHROUGH_OFF),
        ..Default::default()
    };
    for cols in [60u16, 40] {
        let screen = draw_body(&p, images, cols, 8);
        let foot = screen.lines().last().unwrap_or_default().trim_end();
        assert!(foot.ends_with("passthrough off ▸"), "{cols}: {foot}");
        assert!(foot.contains("12 requests blocked"), "{cols}: {foot}");
        assert!(foot.chars().count() <= usize::from(cols), "{cols}: {foot}");
        insta::assert_snapshot!(format!("render_footer_passthrough_off_{cols}x8"), screen);
    }
}
