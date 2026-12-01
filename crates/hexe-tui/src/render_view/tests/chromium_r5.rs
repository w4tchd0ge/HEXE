//! R5: page screenshots (`html.chromium`) drawn at the pane's width,
//! scrolled by cropping locally, with the blocked-request counter.

use super::*;
use hexe_core::render::{PageInfo, PixelPage};

/// A `w × h` page: 20 px bands alternating red and blue, so a slice's
/// position shows in its colours.
fn page(w: u32, h: u32, info: PageInfo) -> PixelPage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let px = if (y / 20) % 2 == 0 {
            [220, 30, 30, 255]
        } else {
            [30, 30, 220, 255]
        };
        for _ in 0..w {
            rgba.extend_from_slice(&px);
        }
    }
    PixelPage {
        id: 77,
        width: w,
        height: h,
        rgba,
        format: "HTML",
        source: (w, h),
        text_not_drawn: false,
        page: Some(info),
    }
}

fn page_render(p: PixelPage) -> Arc<Rendered> {
    Arc::new(Rendered {
        category: Category::Html,
        renderer: "html.chromium",
        renderer_name: "Chromium",
        output: RenderOutput::Pixels(p),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![
            ("html.chromium", "Chromium"),
            ("html.text", "HTML text"),
            (TEXT_ID, "Decoded body"),
        ],
        decoded_len: 100,
        width: Some(47),
    })
}

fn info(blocked: u32, full_height: u32) -> PageInfo {
    PageInfo {
        blocked,
        full_height,
        ..PageInfo::default()
    }
}

#[test]
fn page_views_fill_the_width_and_crop_the_height() {
    let mode = image::ImageMode::default(); // 10 × 20 px cells
                                            // 470 px wide in 47 cells: one source px per screen px.
    let v = image::page_view(470, 2000, (47, 10), &mode, 0);
    assert_eq!((v.cols, v.rows, v.total_rows, v.top), (47, 10, 100, 0));
    assert_eq!(v.crop, (0, 200));
    assert_eq!(v.max_top(), 90);
    let v = image::page_view(470, 2000, (47, 10), &mode, 5);
    assert_eq!(v.crop, (100, 200));
    // Past the end: clamped so the view stays full.
    let v = image::page_view(470, 2000, (47, 10), &mode, 1000);
    assert_eq!((v.top, v.crop), (90, (1800, 200)));
    // A wider page is scaled down to the pane: 940 px in 47 cells.
    let v = image::page_view(940, 2000, (47, 10), &mode, 0);
    assert_eq!((v.cols, v.total_rows, v.crop), (47, 50, (0, 400)));
    // A narrow page keeps its natural width.
    let v = image::page_view(200, 100, (47, 10), &mode, 0);
    assert_eq!((v.cols, v.rows, v.total_rows), (20, 5, 5));
    assert_eq!(v.crop, (0, 100));
    // Degenerate sizes never panic and stay inside the page.
    for (w, h, a) in [(1, 1, (1, 1)), (0, 0, (0, 0)), (5000, 1, (3, 40))] {
        let v = image::page_view(w, h, a, &mode, u32::MAX);
        assert!(v.crop.0 + v.crop.1 <= h.max(1), "{v:?}");
        assert!(v.crop.1 >= 1);
    }
}

#[test]
fn crops_are_row_slices() {
    let p = page(4, 100, info(0, 100));
    let c = image::crop(&p, 20, 20);
    assert_eq!((c.width, c.height, c.rgba.len()), (4, 20, 4 * 20 * 4));
    assert_eq!(&c.rgba[..4], &[30, 30, 220, 255], "the second band");
    // Out of range: clamped, never empty, never a panic.
    let c = image::crop(&p, 1000, 50);
    assert_eq!(c.height, 1);
    let c = image::crop(&p, 90, 50);
    assert_eq!(c.height, 10);
}

#[test]
fn the_page_footer_counts_blocked_requests() {
    use super::super::draw::{blocked_counter, picture_footer};
    assert_eq!(blocked_counter(&info(1, 0)), "1 request blocked");
    assert_eq!(blocked_counter(&info(12, 0)), "12 requests blocked");
    let r6 = PageInfo {
        blocked: 3,
        images_history: 2,
        images_live: 1,
        full_height: 0,
        pdf: None,
    };
    assert_eq!(
        blocked_counter(&r6),
        "3 requests blocked · 2 images from history · 1 live"
    );
    let p = page(470, 2000, info(12, 2000));
    let mode = image::ImageMode::default();
    let full = |c| {
        let (l, t) = picture_footer(&p, &mode, c);
        match t {
            Some(t) => format!("{l} · {t}"),
            None => l,
        }
    };
    assert_eq!(
        full(80),
        "HTML · 470 × 2000 px · 12 requests blocked · builtin · halfblocks ▸"
    );
    assert_eq!(full(47), "HTML · 470 × 2000 px · 12 requests blocked");
    assert_eq!(full(40), "470 × 2000 px · 12 requests blocked");
    assert_eq!(full(20), "12 requests blocked");
    for cols in 0..90u16 {
        assert!(full(cols).chars().count() <= usize::from(cols), "{cols}");
    }
}

/// The page is drawn from the top at the pane's width; scrolling moves
/// the cropped slice and stops at the end.
#[test]
fn a_page_scrolls_by_cropping() {
    let mut p = picture_pane(page_render(page(470, 2000, info(9, 2000))));
    let mut store = image::ImageStore::default();
    let frame = |p: &RenderPane, store: &mut image::ImageStore| {
        let (_, hits) = draw_with(
            p,
            image::ImageCx {
                store: Some(store),
                ..Default::default()
            },
        );
        image::encode_all(store, &hits);
        let (screen, hits) = draw_with(
            p,
            image::ImageCx {
                store: Some(store),
                ..Default::default()
            },
        );
        let [placed] = hits.images() else {
            panic!("one placement: {:?}", hits.images());
        };
        (screen, placed.clone())
    };
    let (screen, top) = frame(&p, &mut store);
    insta::assert_snapshot!("render_page_top_80x24", screen);
    // Content area: 47 × 11 rows; the header and the footer take two.
    assert_eq!((top.rect.x, top.rect.width), (17, 47), "{screen}");
    assert_eq!(top.key.crop, Some((0, 200)));
    assert!(screen.contains("HTML · Chromium ▸"), "{screen}");
    assert!(screen.contains("9 requests blocked"), "{screen}");
    p.scroll_by(3);
    let (_, down) = frame(&p, &mut store);
    assert_eq!(down.key.crop, Some((60, 200)));
    assert_eq!(down.rect, top.rect, "same place, another slice");
    p.scroll_to(false);
    let (screen, end) = frame(&p, &mut store);
    insta::assert_snapshot!("render_page_end_80x24", screen);
    assert_eq!(end.key.crop, Some((1800, 200)));
    p.scroll_by(5);
    let (_, still) = frame(&p, &mut store);
    assert_eq!(still.key.crop, end.key.crop, "no scrolling past the end");
    p.scroll_to(true);
    assert_eq!(p.page_top(), 0);
    p.scroll_by(-4);
    assert_eq!(p.page_top(), 0);
}

#[test]
fn a_cut_page_says_so() {
    let p = picture_pane(page_render(page(470, 400, info(0, 23_000))));
    let (screen, _) = draw_with(
        &p,
        image::ImageCx {
            store: Some(&image::ImageStore::default()),
            ..Default::default()
        },
    );
    assert!(
        screen.contains("Page cut at 400 px of 23000 px"),
        "{screen}"
    );
}
