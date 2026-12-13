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
    let c = image::crop(&p, 20, 20, None);
    assert_eq!((c.width, c.height, c.rgba.len()), (4, 20, 4 * 20 * 4));
    assert_eq!(&c.rgba[..4], &[30, 30, 220, 255], "the second band");
    // Out of range: clamped, never empty, never a panic.
    let c = image::crop(&p, 1000, 50, None);
    assert_eq!(c.height, 1);
    let c = image::crop(&p, 90, 50, None);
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
        scale: 1,
        pdf: None,
        ..PageInfo::default()
    };
    assert_eq!(
        blocked_counter(&r6),
        "3 requests blocked · 2 images from history · 1 live"
    );
    let p = page(470, 2000, info(12, 2000));
    let mode = image::ImageMode::default();
    let full = |c| {
        let (l, t) = picture_footer(&p, &mode, None, c);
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
    // Run 3, S7: at `scale = 2` the picture is twice the page's pixels;
    // the notice gives the page's (CSS px), as at scale 1.
    let at_2 = PageInfo {
        full_height: 44_102,
        scale: 2,
        ..PageInfo::default()
    };
    let p = picture_pane(page_render(page(940, 800, at_2)));
    let (screen, _) = draw_with(
        &p,
        image::ImageCx {
            store: Some(&image::ImageStore::default()),
            ..Default::default()
        },
    );
    assert!(
        screen.contains("Page cut at 400 px of 22051 px"),
        "{screen}"
    );
    assert_eq!(PageInfo::default().css_px(7), 7, "no scale: one");
    assert_eq!(at_2.css_px(16_384), 8192);
}

/// Renderer audit run 2, R6 and R11: the pane shrinks under a page that
/// was rendered for its old width. Until the render for the new width
/// lands, the page is shown pixel for pixel, cut off at the pane's edge:
/// first the encoding already drawn, cut to the part left (kitty crops
/// its pixels; run 3, S4: a Sixel is cut and an iTerm2 picture framed
/// again from its own pixels, so no frame shows blurred half blocks),
/// then the same cut encoded from the source. Never the whole page
/// squeezed into the pane.
#[test]
fn a_shrunk_page_is_cropped_until_its_reflow_lands() {
    use hexe_core::render::GraphicsProtocol as G;
    for protocol in [G::Kitty, G::Sixel, G::Iterm2] {
        // Rendered for 47 columns of 10 × 20 px cells: 470 px wide.
        let p = picture_pane(page_render(page(470, 2000, info(0, 2000))));
        let mut store = image::ImageStore::default();
        let screen_area = Rect::new(0, 0, 80, 24);
        let (_, hits) = draw_with(&p, images_for(&store, protocol));
        image::encode_all(&mut store, &hits);
        let (_, hits) = draw_with(&p, images_for(&store, protocol));
        let first = hits.images()[0].clone();
        assert!(first.ready && !p.reflow_pending(), "{protocol:?}");
        assert_eq!((first.key.cols, first.key.rows), (47, 10));
        assert_eq!((first.key.crop, first.key.clip), (Some((0, 200)), None));
        let mut layer = image::layer::ImageLayer::default();
        let mut out = Vec::new();
        layer
            .sync(screen_area, hits.images(), &store, &mut out)
            .unwrap();

        // The pane shrinks to 30 columns: a render for that width is due.
        let small = as_framed(Rect::new(15, 2, 33, 14));
        let (screen, hits) = draw_in(&p, images_for(&store, protocol), small);
        assert!(p.reflow_pending(), "{protocol:?}");
        let [now] = hits.images() else {
            panic!("one placement: {:?}", hits.images());
        };
        assert!(!now.ready && now.wanted() && !now.spinning());
        // Wanted: the page's left 300 px, 200 px of them, over 30 × 10
        // cells: one source pixel a screen pixel, as before the resize.
        assert_eq!((now.key.cols, now.key.rows), (30, 10), "{protocol:?}");
        assert_eq!(
            (now.key.crop, now.key.clip),
            (Some((0, 200)), Some((0, 300)))
        );
        assert_eq!(image::target_px(&now.key), (300, 200));
        // Meanwhile: the old encoding's left 30 of its 47 columns.
        let stale = now.stale.clone().expect("the old encoding stands in");
        assert_eq!(stale.key, first.key);
        assert_eq!(stale.rect, now.rect, "{protocol:?}: cut to the rect");
        assert!(stale.pixels, "{protocol:?}: its own pixels, cut off");
        let row: String = screen
            .lines()
            .nth(usize::from(stale.rect.y))
            .unwrap_or_default()
            .chars()
            .skip(usize::from(stale.rect.x))
            .take(30)
            .collect();
        // Half blocks under kitty; blank under Sixel / iTerm2 pixels (run
        // 4, R4-3: nothing blurred shows before the pixels).
        let under = if protocol == G::Kitty { "▀" } else { " " };
        assert_eq!(row, under.repeat(30), "{screen}");
        assert_eq!(now.blank, protocol != G::Kitty, "{protocol:?}");
        out.clear();
        let wrote = layer
            .sync(screen_area, hits.images(), &store, &mut out)
            .unwrap();
        let wire = String::from_utf8_lossy(&out).into_owned();
        assert!(wrote, "{protocol:?}");
        // The same pixels, 300 × 200 px of them over 30 × 10 cells.
        let cut = match protocol {
            G::Kitty => ",w=300,h=200,c=30,r=10,C=1",
            G::Sixel => "\"1;1;300;200#",
            _ => ";width=30;height=10;preserveAspectRatio=1;",
        };
        assert!(wire.contains(cut), "{protocol:?}: {wire:.120}");
        let at = format!("\x1b[{};{}H", stale.rect.y + 1, stale.rect.x + 1);
        assert!(wire.contains(&at), "{protocol:?}: at the rect's corner");

        // The cut lands: its own 300 × 200 px, not 470 px scaled down.
        image::encode_all(&mut store, &hits);
        let (_, hits) = draw_in(&p, images_for(&store, protocol), small);
        let cut = hits.images()[0].clone();
        assert!(cut.ready && cut.stale.is_none(), "{protocol:?}");
        let enc = store.get(&cut.key).expect("encoded");
        let seq = String::from_utf8_lossy(enc.escape.as_deref().unwrap_or_default()).into_owned();
        match protocol {
            G::Kitty => assert!(seq.contains(",s=300,v=200,"), "{seq:.80}"),
            G::Sixel => assert!(seq.contains("\"1;1;300;200"), "{seq:.80}"),
            _ => assert!(seq.contains(";width=30;height=10;"), "{seq:.120}"),
        }

        // Wider than the page again: the first encoding, from the store,
        // in the first frame.
        let (_, hits) = draw_in(
            &p,
            images_for(&store, protocol),
            as_framed(Rect::new(15, 2, 60, 14)),
        );
        let wide = hits.images()[0].clone();
        assert!(wide.ready && !wide.wanted(), "{protocol:?}");
        assert_eq!(wide.key, first.key);
    }
}

/// The answer to `p`'s pending render from the real engine: the result,
/// or `None` when the render failed (a browser too slow on a loaded
/// machine).
#[cfg(all(feature = "render-chromium", target_os = "linux"))]
async fn real_render(p: &mut RenderPane, rig: &mut RealEngine) -> Option<Arc<Rendered>> {
    let State::Pending { request, .. } = p.state else {
        panic!("pending: {:?}", p.state);
    };
    let n = rig
        .wait_for(
            "rendered",
            |n| matches!(n, EngineNotice::Rendered { request: r, .. } if *r == request),
        )
        .await;
    assert!(p.on_engine(&n));
    match p.state() {
        State::Ready(r) => Some(Arc::clone(r)),
        _ => None,
    }
}

/// Audit D3, end to end with the real browser: on a terminal with no
/// pixel protocol (half blocks), an HTML response is rendered by Chromium
/// and drawn as a half-block picture by the existing encoder, with no
/// pixel escape; with `chromium_on_halfblocks = false` it is HTML text
/// again. Where Chromium or its sandbox is missing the fallback draws,
/// and never blames the terminal's graphics.
#[cfg(all(feature = "render-chromium", target_os = "linux"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn html_on_a_half_block_terminal_is_a_chromium_picture() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    // A terminal that answered no graphics query: half blocks, no
    // measured cell (the page is sized for 8 × 16 px cells).
    let graphics = crate::render_view::graphics::detect(
        Some(&crate::terminal::probe::GraphicsReplies::default()),
        &crate::render_view::graphics::GraphicsEnv::default(),
        None,
        crate::config::render::GraphicsChoice::Auto,
    );
    assert!(!graphics.env().has_pixels());
    assert_eq!(graphics.env().cell_px, (8, 16));
    // What the TUI's default `[render]` hands the engine.
    let mut settings = crate::config::render::RenderOptions::default().settings;
    settings.limits.timeout = std::time::Duration::from_secs(8);
    assert!(settings.chromium.on_halfblocks, "on by default");
    handle.configure_render(settings.clone(), graphics.env());
    let mut cx = ToolCx::new(Some(handle.clone()));
    let mut p = RenderPane::default();
    let html = response("<body style='margin:0;background:#c81e1e'><h1>Hello</h1></body>");
    p.set_subject(Some(&html), &mut cx);
    p.run(RenderCmd::ShowRender, &mut cx);
    let Some(r) = real_render(&mut p, &mut rig).await else {
        eprintln!("skipped: the render failed here ({:?})", p.state());
        return;
    };
    if r.renderer != "html.chromium" {
        let said = r
            .notes
            .iter()
            .chain(&r.build_notes)
            .any(|n| n.contains("no terminal graphics"));
        assert!(!said, "{:?} {:?}", r.notes, r.build_notes);
        eprintln!("skipped: Chromium is unavailable here ({})", r.renderer);
        return;
    }
    let RenderOutput::Pixels(page) = &r.output else {
        panic!("a picture: {:?}", r.renderer);
    };
    assert!(page.page.is_some(), "a page screenshot");
    assert!(page.width >= 320 && page.height > 0);
    // Drawn as half blocks.
    let mut store = image::ImageStore::default();
    fn cx_of(store: &image::ImageStore) -> image::ImageCx<'_> {
        image::ImageCx {
            store: Some(store),
            ..Default::default()
        }
    }
    let (_, hits) = draw_with(&p, cx_of(&store));
    image::encode_all(&mut store, &hits);
    let (screen, hits) = draw_with(&p, cx_of(&store));
    let [placed] = hits.images() else {
        panic!("one placement: {:?}", hits.images());
    };
    assert!(placed.ready);
    assert!(screen.contains("HTML · Chromium"), "{screen}");
    assert!(screen.contains('▀'), "{screen}");
    let enc = store.get(&placed.key).expect("encoded");
    assert!(enc.escape.is_none(), "half blocks only, no pixel escape");
    // The page's red background reaches the cells.
    assert!(
        enc.cells.iter().any(|c| matches!(
            c.bg,
            ratatui::style::Color::Rgb(r, g, b) if r > 150 && g < 80 && b < 80
        )),
        "the page's background is in the half blocks"
    );
    // Turned off: Chromium is not used on half blocks.
    settings.chromium.on_halfblocks = false;
    handle.configure_render(settings, graphics.env());
    p.configure(
        true,
        std::time::Duration::from_secs(8),
        hexe_core::render::Choices::default(),
        &mut cx,
    );
    let r = real_render(&mut p, &mut rig)
        .await
        .expect("HTML text needs no browser");
    assert_eq!(r.renderer, "html.text");
}

/// Renderer audit run 3, S2: a page wider than the pane (a fixed
/// `[render.chromium] viewport`, with or without `scale`) is shown shrunk
/// and still scrolls by rows of the pane: PgDn moves the slice, End
/// reaches the page's last pixel row, and the slice shown now is asked
/// for even while the job of the one scrolled past still runs.
#[test]
fn a_page_shrunk_into_the_pane_scrolls_to_its_end() {
    use hexe_core::render::GraphicsProtocol as G;
    // viewport 2560 at scale 1 (cut at 16 Mpx / 2560) and at scale 2.
    for (w, h) in [(2560u32, 6553u32), (5120, 3276)] {
        let mut r = page_render(page(w, h, info(0, 22_051)));
        // A fixed viewport does not follow the pane: no reflow is due.
        Arc::get_mut(&mut r).expect("one owner").width = None;
        let mut p = picture_pane(r);
        let mut store = image::ImageStore::default();
        let mode = image::ImageMode {
            protocol: G::Kitty,
            cell: (9, 18),
            ..image::ImageMode::default()
        };
        fn cx(store: &image::ImageStore, mode: image::ImageMode) -> image::ImageCx<'_> {
            image::ImageCx {
                store: Some(store),
                mode,
                ..Default::default()
            }
        }
        // An 80-column pane: 77 columns of picture.
        let rect = as_framed(Rect::new(0, 0, 80, 24));
        let (_, hits) = draw_in(&p, cx(&store, mode), rect);
        let top = hits.images()[0].clone();
        assert!(!p.reflow_pending(), "{w}");
        assert_eq!(top.key.cols, 77, "{w}: shrunk to the pane's width");
        let (y0, slice) = top.key.crop.expect("a slice");
        assert_eq!(y0, 0);
        assert!(slice < h, "{w}: taller than the pane: {slice} of {h}");
        // Its job runs (megapixels are scaled down).
        store.start(top.key);
        assert!(scroll_action(&mut p, &Action::PageDown));
        assert!(p.page_top() > 0, "{w}: PgDn moves");
        let (_, hits) = draw_in(&p, cx(&store, mode), rect);
        let down = hits.images()[0].clone();
        assert!(down.key.crop.expect("a slice").0 > 0, "{w}: {:?}", down.key);
        assert!(down.wanted() && store.can_start(&down.key), "{w}");
        // End: the last row of the page is in the slice.
        assert!(scroll_action(&mut p, &Action::ScrollBottom));
        let (_, hits) = draw_in(&p, cx(&store, mode), rect);
        let end = hits.images()[0].clone();
        let (y, n) = end.key.crop.expect("a slice");
        assert_eq!(y + n, h, "{w}: End shows the page's last row");
        assert_eq!(end.rect, top.rect, "{w}: same place, another slice");
        // It encodes and is drawn; scaling a slice of megapixels is not
        // what a scroll step waits on.
        store.start(end.key);
        let work = crate::testkit::cpu::Work::start();
        let enc = image::encode(end.source.page().expect("a page"), &end.key);
        let cpu = work.cpu();
        assert!(cpu < Duration::from_millis(600), "{w}: {n} rows: {cpu:?}");
        assert!(store.finish(end.key, Some(Arc::new(enc))));
        let (_, hits) = draw_in(&p, cx(&store, mode), rect);
        assert!(hits.images()[0].ready, "{w}");
        // Home returns to the first slice.
        assert!(scroll_action(&mut p, &Action::ScrollTop));
        let (_, hits) = draw_in(&p, cx(&store, mode), rect);
        assert_eq!(hits.images()[0].key, top.key, "{w}");
    }
}

/// Renderer audit run 3, S6: the pane grows under a page rendered for its
/// old width. The old picture stays as it is (never stretched) and, until
/// the render for the new width lands, the cells beside it are the page's
/// edge colour, over the picture's rows only. A page that does not follow
/// the pane's width (a fixed viewport) gets no such strip.
#[test]
fn a_grown_pane_shows_the_page_colour_beside_the_old_picture() {
    use ratatui::style::Color;
    let white_page = || {
        let mut p = page(470, 2000, info(0, 2000));
        p.rgba.fill(255);
        p
    };
    fn cx(store: &image::ImageStore) -> image::ImageCx<'_> {
        image::ImageCx {
            store: Some(store),
            ..Default::default()
        }
    }
    let white = Color::Rgb(255, 255, 255);
    // Rendered for 47 columns of 10 × 20 px cells: 470 px wide.
    let p = picture_pane(page_render(white_page()));
    let mut store = image::ImageStore::default();
    let (_, hits) = draw_with(&p, cx(&store));
    image::encode_all(&mut store, &hits);
    let (_, hits) = draw_with(&p, cx(&store));
    let first = hits.images()[0].clone();
    assert!(first.ready && !p.reflow_pending());
    // The pane grows by 13 columns: a render for that width is due.
    let wide = as_framed(Rect::new(10, 2, 63, 14));
    let (buf, hits) = draw_buf(&p, cx(&store), wide);
    assert!(p.reflow_pending());
    let [now] = hits.images() else {
        panic!("one placement: {:?}", hits.images());
    };
    assert!(now.ready && !now.wanted(), "the old picture, as it is");
    assert_eq!((now.key, now.rect.width), (first.key, 47));
    let (right, edge) = (now.rect.right(), wide.right());
    assert_eq!(edge - right, 13, "the strip the old picture leaves");
    for y in now.rect.top()..now.rect.bottom() {
        for x in right..edge {
            let cell = &buf[(x, y)];
            assert_eq!((cell.symbol(), cell.bg), (" ", white), "({x}, {y})");
        }
    }
    // Only beside the picture: not the footer row, not past the pane.
    assert_ne!(buf[(right, now.rect.bottom())].bg, white);
    assert_ne!(buf[(edge, now.rect.top())].bg, white);
    // A fixed viewport: the page keeps its width, nothing is on its way.
    let mut r = page_render(white_page());
    Arc::get_mut(&mut r).expect("one owner").width = None;
    let p = picture_pane(r);
    let (buf, hits) = draw_buf(&p, cx(&store), wide);
    assert!(!p.reflow_pending());
    let fixed = hits.images()[0].clone();
    assert!(fixed.ready && fixed.rect.width == 47);
    assert_ne!(buf[(fixed.rect.right(), fixed.rect.top())].bg, white);
}

/// Renderer audit run 4, R4-2 (regression of S6): the strip beside the
/// old picture takes the page's background, the colour most of its right
/// edge has over the whole page, not the colour of the picture's last
/// column. Here a magenta block crosses the edge at the top and the pane
/// is a few rows tall: every row of the picture ends in the block, yet
/// the strip is white. Without one colour over half the edge (stripes),
/// the strip keeps the theme's background.
#[test]
fn the_strip_beside_an_old_picture_is_the_page_background_not_a_block_it_crosses() {
    use ratatui::style::Color;
    let marked_page = || {
        let mut p = page(470, 2000, info(0, 2000));
        p.rgba.fill(255);
        // A 120 px magenta marker at the top right, as the audit pages.
        for y in 0..120usize {
            for x in 350..470usize {
                let at = (y * 470 + x) * 4;
                p.rgba[at..at + 4].copy_from_slice(&[255, 0, 255, 255]);
            }
        }
        p
    };
    fn cx(store: &image::ImageStore) -> image::ImageCx<'_> {
        image::ImageCx {
            store: Some(store),
            ..Default::default()
        }
    }
    let (white, magenta) = (Color::Rgb(255, 255, 255), Color::Rgb(255, 0, 255));
    let p = picture_pane(page_render(marked_page()));
    let mut store = image::ImageStore::default();
    let (_, hits) = draw_with(&p, cx(&store));
    image::encode_all(&mut store, &hits);
    let (_, hits) = draw_with(&p, cx(&store));
    assert!(hits.images()[0].ready);
    // The pane grows and gets short: a few rows of picture, all of them
    // beside the marker (its last column is magenta).
    let wide = as_framed(Rect::new(10, 2, 63, 7));
    let (buf, hits) = draw_buf(&p, cx(&store), wide);
    assert!(p.reflow_pending());
    let now = hits.images()[0].clone();
    assert!(now.rect.height >= 2, "{:?}", now.rect);
    let edge = &buf[(now.rect.right() - 1, now.rect.top())];
    assert_eq!(edge.fg, magenta, "the picture's last column is the marker");
    for y in now.rect.top()..now.rect.bottom() {
        let cell = &buf[(now.rect.right(), y)];
        assert_eq!((cell.symbol(), cell.bg), (" ", white), "row {y}");
    }
    // Red and blue bands, half and half: no background, no strip.
    let p = picture_pane(page_render(page(470, 2000, info(0, 2000))));
    let mut store = image::ImageStore::default();
    let (_, hits) = draw_with(&p, cx(&store));
    image::encode_all(&mut store, &hits);
    let _ = draw_with(&p, cx(&store));
    let (buf, hits) = draw_buf(&p, cx(&store), wide);
    let now = hits.images()[0].clone();
    assert!(p.reflow_pending() && (now.ready || now.stale.is_some()));
    let beside = buf[(now.rect.right(), now.rect.top())].bg;
    assert!(
        ![Color::Rgb(220, 30, 30), Color::Rgb(30, 30, 220)].contains(&beside),
        "{beside:?}"
    );
    assert_eq!(
        image::edge_colour(&marked_page(), 470, [0, 0, 0]),
        Some([255, 255, 255])
    );
    assert_eq!(image::edge_colour(&marked_page(), 0, [0, 0, 0]), None);
}

/// Renderer audit run 4, R4-3: on xterm the first frame after PgDn showed
/// the new slice as blurred half blocks before its Sixel arrived. The
/// cells under Sixel and iTerm2 pixels are now blank and stay the same
/// from slice to slice: the frame waiting for the new slice has no half
/// block in the picture's rect and writes none of its cells (the old
/// pixels stay), and the frame with it writes none either, only the new
/// picture over the old one. When the picture goes, the layer asks for
/// its cells to be written again (blank cells often stay the same).
#[test]
fn a_scrolled_sixel_keeps_its_cells_so_no_half_block_frame_shows() {
    use hexe_core::render::GraphicsProtocol as G;
    for protocol in [G::Sixel, G::Iterm2] {
        let mut r = page_render(page(470, 2000, info(0, 2000)));
        Arc::get_mut(&mut r).expect("one owner").width = None;
        let mut p = picture_pane(r);
        let mut store = image::ImageStore::default();
        let screen = Rect::new(0, 0, 80, 24);
        let (_, hits) = draw_with(&p, images_for(&store, protocol));
        image::encode_all(&mut store, &hits);
        let (before, hits) = draw_buf(
            &p,
            images_for(&store, protocol),
            as_framed(Rect::new(15, 2, 50, 14)),
        );
        let top = hits.images()[0].clone();
        assert!(top.ready && top.blank, "{protocol:?}");
        let mut layer = image::layer::ImageLayer::default();
        let mut out = Vec::new();
        assert!(layer.sync(screen, hits.images(), &store, &mut out).unwrap());
        assert!(layer.may_erase());

        assert!(scroll_action(&mut p, &Action::PageDown));
        let (waiting, hits) = draw_buf(
            &p,
            images_for(&store, protocol),
            as_framed(Rect::new(15, 2, 50, 14)),
        );
        let down = hits.images()[0].clone();
        assert!(!down.ready && down.key.crop != top.key.crop, "{protocol:?}");
        let no_half_blocks = |buf: &ratatui::buffer::Buffer| {
            top.rect
                .positions()
                .all(|at| buf.cell(at).is_some_and(|c| c.symbol() == " "))
        };
        assert!(no_half_blocks(&waiting), "{protocol:?}: waiting frame");
        let changed = |a: &ratatui::buffer::Buffer, b: &ratatui::buffer::Buffer| {
            top.rect
                .positions()
                .filter(|&at| a.cell(at) != b.cell(at))
                .count()
        };
        assert_eq!(changed(&before, &waiting), 0, "{protocol:?}: cells kept");
        out.clear();
        layer.sync(screen, hits.images(), &store, &mut out).unwrap();
        assert!(layer.take_repaint().is_empty(), "{protocol:?}");

        image::encode_all(&mut store, &hits);
        let (landed, hits) = draw_buf(
            &p,
            images_for(&store, protocol),
            as_framed(Rect::new(15, 2, 50, 14)),
        );
        assert!(hits.images()[0].ready && no_half_blocks(&landed));
        assert_eq!(changed(&waiting, &landed), 0, "{protocol:?}: cells kept");
        out.clear();
        assert!(layer.sync(screen, hits.images(), &store, &mut out).unwrap());
        assert!(!out.is_empty() && layer.take_repaint().is_empty());

        // The picture goes: its cells are written again.
        out.clear();
        layer.sync(screen, &[], &store, &mut out).unwrap();
        let repaint = layer.take_repaint();
        let cells: usize = repaint.iter().map(|r| r.area() as usize).sum();
        assert_eq!(cells, top.rect.area() as usize, "{protocol:?}");
        assert!(repaint.iter().all(|r| top.rect.contains(r.as_position())));
        assert!(!layer.may_erase());

        // Under an overlay the half blocks come back (the backdrop dims
        // them).
        let covered = image::ImageCx {
            covered: true,
            ..images_for(&store, protocol)
        };
        let (buf, hits) = draw_buf(&p, covered, as_framed(Rect::new(15, 2, 50, 14)));
        assert!(
            !hits.images()[0].blank && !no_half_blocks(&buf),
            "{protocol:?}"
        );
    }
}
/// Renderer audit run 5, R5-4: PgDn (and End) pressed while the page is
/// still rendering used to be dropped; the picture opened at the top. They
/// now move the page that lands, clamped to its end.
#[test]
fn scroll_keys_pressed_before_the_page_lands_move_it() {
    // The slice drawn: `(top, height)` in source pixels; one row is 20 px
    // (a 470 px page in 47 columns of 10 × 20 px cells).
    let slice = |p: &RenderPane| {
        let store = image::ImageStore::default();
        let (_, hits) = draw_with(
            p,
            image::ImageCx {
                store: Some(&store),
                ..Default::default()
            },
        );
        hits.images()[0].key.crop.expect("a slice")
    };
    let landed = || page_render(page(470, 2000, info(0, 2000)));
    // PgDn twice.
    let mut p = pending_pane(&response("<p>x"));
    assert!(scroll_action(&mut p, &Action::PageDown));
    assert!(scroll_action(&mut p, &Action::PageDown));
    assert!(answer(&mut p, Ok(landed())));
    let moved = p.page_top();
    assert!(moved > 0, "PgDn kept");
    assert_eq!(slice(&p).0, moved * 20, "the slice follows");
    p.scroll_by(-1);
    assert_eq!(p.page_top(), moved - 1, "and moves on from there");

    // More than the page has: the last slice, and Up moves at once.
    let mut p = pending_pane(&response("<p>x"));
    p.scroll_by(10_000);
    assert!(answer(&mut p, Ok(landed())));
    let (y, n) = slice(&p);
    assert_eq!(y + n, 2000, "clamped to the last slice");
    let end = y / 20;
    p.scroll_by(-1);
    assert_eq!(p.page_top(), end - 1, "Up moves from the end");

    // End: the last slice (a page's end is known only once it is drawn,
    // so a small move after End while pending still ends there).
    let mut p = pending_pane(&response("<p>x"));
    assert!(scroll_action(&mut p, &Action::ScrollBottom));
    p.scroll_by(-1);
    assert!(answer(&mut p, Ok(landed())));
    let (y, n) = slice(&p);
    assert_eq!(y + n, 2000);

    // PgDn then Home: the top.
    let mut p = pending_pane(&response("<p>x"));
    assert!(scroll_action(&mut p, &Action::PageDown));
    assert!(scroll_action(&mut p, &Action::ScrollTop));
    assert!(answer(&mut p, Ok(landed())));
    assert_eq!(p.page_top(), 0);

    // A failed render forgets it: the next one opens at the top.
    let mut p = pending_pane(&response("<p>x"));
    p.scroll_by(5);
    assert!(answer(
        &mut p,
        Err(RenderFailure {
            category: None,
            message: "x".into(),
            alternatives: Vec::new(),
            renderer: None,
        })
    ));
    p.state = State::Pending {
        request: 7,
        since: Instant::now(),
    };
    assert!(answer(&mut p, Ok(landed())));
    assert_eq!(p.page_top(), 0);
}

/// A page captured `w` px wide for a viewport `view` px wide (run 5,
/// R5-1), `full` px wide as laid out.
fn wide_info(view: u32, full: u32) -> PageInfo {
    PageInfo {
        blocked: 2,
        full_height: 2000,
        full_width: full,
        view_width: view,
        ..PageInfo::default()
    }
}

/// R5-1: a page captured beyond its viewport is drawn at the viewport's
/// scale (not squeezed into the pane) and spans more columns than the
/// pane; the visible columns are a horizontal slice of the source.
#[test]
fn a_wide_page_view_spans_more_columns_than_the_pane() {
    let mode = image::ImageMode::default(); // 10 × 20 px cells
                                            // 3000 px captured, a 1000 px viewport, 100 columns: scale 1.
    let v = image::page_view_at(3000, 2000, 1000, (100, 10), &mode, 0, 0);
    assert_eq!((v.cols, v.rows, v.total_cols, v.left), (100, 10, 300, 0));
    assert_eq!((v.max_left(), v.clip), (200, Some((0, 1000))));
    assert_eq!(v.crop, (0, 200));
    let v = image::page_view_at(3000, 2000, 1000, (100, 10), &mode, 0, 50);
    assert_eq!(v.clip, Some((500, 1000)));
    // Past the right edge: clamped so the view stays full.
    let v = image::page_view_at(3000, 2000, 1000, (100, 10), &mode, 0, u32::MAX);
    assert_eq!((v.left, v.clip), (200, Some((2000, 1000))));
    // A 1000 px viewport in 50 columns: scale ½, the wide part too.
    let v = image::page_view_at(3000, 2000, 1000, (50, 10), &mode, 0, 100);
    assert_eq!(
        (v.total_cols, v.left, v.clip),
        (150, 100, Some((2000, 1000)))
    );
    assert_eq!(v.crop, (0, 400));
    // A page its viewport's width: no pan, no clip, as before.
    let v = image::page_view_at(1000, 2000, 1000, (100, 10), &mode, 0, 40);
    assert_eq!(
        (v.total_cols, v.left, v.max_left(), v.clip),
        (100, 0, 0, None)
    );
    assert_eq!(v, image::page_view(1000, 2000, (100, 10), &mode, 0));
    // Degenerate sizes never panic and stay inside the page.
    for (w, view, a, left) in [
        (1, 0, (1, 1), u32::MAX),
        (0, 0, (0, 0), 5),
        (5000, 7000, (3, 40), 9),
        (16_384, 1, (500, 40), u32::MAX),
    ] {
        let v = image::page_view_at(w, 100, view, a, &mode, 0, left);
        if let Some((x, cw)) = v.clip {
            assert!(cw >= 1 && x + cw <= w.max(1), "{v:?}");
        }
    }
    // The crop takes the columns asked for.
    let mut p = page(6, 2, info(0, 2));
    for i in 0..12 {
        p.rgba[i * 4] = u8::try_from(i % 6).unwrap();
    }
    let reds = |c: &PixelPage| -> Vec<u8> { c.rgba.iter().step_by(4).copied().collect() };
    let c = image::crop(&p, 0, 2, Some((3, 2)));
    assert_eq!((c.width, c.height), (2, 2));
    assert_eq!(reds(&c), [3, 4, 3, 4]);
    let c = image::crop(&p, 0, 2, Some((9, 9)));
    assert_eq!((c.width, reds(&c)), (1, vec![5, 5]));
}

/// R5-1: Left / Right pan a page wider than the pane (and the encoded
/// slice's x offset follows), Shift+Left / Shift+Right reach its edges,
/// a horizontal wheel and Shift+wheel pan too, and the footer says where
/// the view is. Pages that fit leave the keys alone.
#[test]
fn a_wide_page_pans_to_its_right_edge() {
    use crate::action::{MouseAt, ScrollDir};
    use crate::keymap::chord::Key;
    use crate::keymap::{KeyChord, Mods};
    let mut p = picture_pane(page_render(page(1410, 2000, wide_info(470, 1410))));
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
    let (screen, first) = frame(&p, &mut store);
    insta::assert_snapshot!("render_page_wide_left_80x24", screen);
    assert_eq!((first.key.cols, first.key.clip), (47, Some((0, 470))));
    assert!(screen.contains("↔ 0–470 of 1410 px"), "{screen}");
    assert!(!screen.contains("Page cut"), "the whole width: {screen}");
    let key = |key, shift| {
        Action::Key(KeyChord {
            mods: Mods {
                shift,
                ..Mods::NONE
            },
            key,
        })
    };
    assert!(scroll_action(&mut p, &key(Key::Right, false)));
    assert_eq!(p.page_left(), u32::from(PAN_COLS));
    let (_, moved) = frame(&p, &mut store);
    assert_eq!(moved.key.clip, Some((80, 470)), "the crop's x offset");
    assert_eq!(moved.rect, first.rect, "same place, another slice");
    assert!(scroll_action(&mut p, &key(Key::Right, true)));
    let (screen, end) = frame(&p, &mut store);
    insta::assert_snapshot!("render_page_wide_right_80x24", screen);
    assert_eq!(end.key.clip, Some((940, 470)), "the right edge");
    assert!(screen.contains("↔ 940–1410 of 1410 px"), "{screen}");
    assert!(scroll_action(&mut p, &key(Key::Right, false)));
    assert_eq!(p.page_left(), 94, "no panning past the edge");
    assert!(scroll_action(&mut p, &key(Key::Left, true)));
    assert_eq!(p.page_left(), 0);
    assert!(scroll_action(&mut p, &key(Key::Left, false)));
    assert_eq!(p.page_left(), 0);
    // The wheel: horizontal, and Shift+wheel (as in the editor).
    let wheel = |dir, shift| Action::Scroll {
        at: MouseAt {
            column: 30,
            row: 8,
            target: None,
            mods: Mods {
                shift,
                ..Mods::NONE
            },
        },
        dir,
    };
    p.wheel(0, &wheel(ScrollDir::Right, false));
    assert_eq!(p.page_left(), u32::from(PAN_COLS));
    p.wheel(3, &wheel(ScrollDir::Down, true));
    assert_eq!((p.page_left(), p.page_top()), (2 * u32::from(PAN_COLS), 0));
    p.wheel(-3, &wheel(ScrollDir::Up, true));
    p.wheel(0, &wheel(ScrollDir::Left, false));
    assert_eq!(p.page_left(), 0);
    p.wheel(3, &wheel(ScrollDir::Down, false));
    assert_eq!(p.page_top(), 3, "a plain wheel still scrolls down");

    // A page that fits: nothing to pan.
    let mut fits = picture_pane(page_render(page(470, 2000, info(0, 2000))));
    let (screen, _) = frame(&fits, &mut store);
    assert!(!screen.contains('↔'), "{screen}");
    assert!(scroll_action(&mut fits, &key(Key::Right, false)));
    assert_eq!(fits.page_left(), 0);
}

/// R5-1: a page wider than the capture's width cap says so, in CSS px,
/// as the height cut does.
#[test]
fn a_page_cut_in_width_says_so() {
    let shown = |p: &RenderPane| {
        draw_with(
            p,
            image::ImageCx {
                store: Some(&image::ImageStore::default()),
                ..Default::default()
            },
        )
        .0
    };
    let p = picture_pane(page_render(page(1410, 400, wide_info(470, 5000))));
    let screen = shown(&p);
    assert!(
        screen.contains("Page cut at 1410 px of 5000 px wide"),
        "{screen}"
    );
    // At scale 2: the page's own (CSS) pixels.
    let at_2 = PageInfo {
        scale: 2,
        ..wide_info(940, 6000)
    };
    let p = picture_pane(page_render(page(2820, 400, at_2)));
    let screen = shown(&p);
    assert!(
        screen.contains("Page cut at 1410 px of 3000 px wide"),
        "{screen}"
    );
    // The whole width captured: no notice.
    let p = picture_pane(page_render(page(1410, 400, wide_info(470, 1410))));
    assert!(!shown(&p).contains("wide"));
}
