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
        let (l, t) = picture_footer(&page, &mode, c);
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
    let (screen, _) = draw(&picture_pane(picture(3, 2)));
    assert!(screen.contains("┃ Image · Image ▸"), "{screen}");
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
    assert!(screen.contains("┃ Image "), "{screen}");
    assert!(!screen.contains("┃ image"), "{screen}");
}
