//! Render view tests: pane state machine, chip and body snapshots at
//! 80×24, the engine request-id round trip, cancellation and the
//! hot-reload invalidation.

use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::http::HttpMessage;
use hexe_core::render::{
    Category, RenderFailure, RenderOutput, Rendered, StyledText, TextLine, TextStyle, TEXT_ID,
};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

use super::draw::{body, chips, CHIPS_WIDTH};
use super::*;
use crate::hit::HitMap;
use crate::keymap::{Context, Keymap};
use crate::testkit::RealEngine;
use crate::tools::{pane_block, RenderCx, Values};

/// The pane a test's Render view lies in (its scroll bar's owner).
const OWNER: (crate::tools::tab::TabId, usize) = (crate::tools::tab::TabId(0), 0);

fn response(body: &str) -> HttpMessage {
    HttpMessage::response(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

fn text(lines: &[&str]) -> StyledText {
    StyledText {
        lines: lines
            .iter()
            .map(|l| {
                let mut t = TextLine::default();
                t.push(l, TextStyle::Plain);
                t
            })
            .collect(),
        cut: None,
        tabular: false,
    }
}

fn ready(alternatives: Vec<(&'static str, &'static str)>, notes: Vec<String>) -> Arc<Rendered> {
    Arc::new(Rendered {
        category: Category::Html,
        renderer: TEXT_ID,
        renderer_name: "Decoded body",
        output: RenderOutput::Text(text(&[
            "<!doctype html>",
            "<title>Login</title>",
            "<form action=/login method=post>",
        ])),
        notes,
        build_notes: Vec::new(),
        alternatives,
        decoded_len: 64,
        width: None,
    })
}

/// A pane showing `msg` with the Render chip on and a fake pending
/// request 7 (no engine).
fn pending_pane(msg: &HttpMessage) -> RenderPane {
    let mut cx = ToolCx::default();
    let mut p = RenderPane::default();
    p.set_subject(Some(msg), &mut cx);
    assert!(p.run(RenderCmd::ShowRender, &mut cx));
    p.state = State::Pending {
        request: 7,
        since: Instant::now(),
    };
    p
}

fn answer(p: &mut RenderPane, result: Result<Arc<Rendered>, RenderFailure>) -> bool {
    p.on_engine(&EngineNotice::Rendered { request: 7, result })
}

#[test]
fn chips_switch_views_and_stale_answers_are_ignored() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    assert!(p.rendering());
    // An answer to another request changes nothing.
    assert!(!p.on_engine(&EngineNotice::Rendered {
        request: 8,
        result: Ok(ready(vec![], vec![])),
    }));
    assert!(matches!(p.state(), State::Pending { .. }));
    assert!(answer(&mut p, Ok(ready(vec![], vec![]))));
    assert!(matches!(p.state(), State::Ready(_)));
    let mut cx = ToolCx::default();
    p.run(RenderCmd::Toggle, &mut cx);
    assert_eq!(p.view(), View::Raw);
    assert!(!p.rendering());
    p.run(RenderCmd::Toggle, &mut cx);
    assert_eq!(p.view(), View::Render);
    // The same response again (same buffer): the result is kept.
    p.set_subject(Some(&msg.clone()), &mut cx);
    assert!(matches!(p.state(), State::Ready(_)));
    // Another response: back to idle (no engine to ask), scroll reset.
    p.scroll = 3;
    p.set_subject(Some(&response("<p>y")), &mut cx);
    assert!(matches!(p.state(), State::Idle));
    assert_eq!(p.scroll(), 0);
    p.set_subject(None, &mut cx);
    assert!(!p.rendering() && !p.has_subject());
}

#[test]
fn disabled_rendering_forces_raw_and_explains() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    let mut cx = ToolCx::default();
    p.configure(
        false,
        std::time::Duration::from_secs(10),
        hexe_core::render::Choices::default(),
        &mut cx,
    );
    assert_eq!(p.view(), View::Raw);
    assert!(!p.enabled() && !p.rendering());
    assert!(p.run(RenderCmd::ShowRender, &mut cx));
    assert_eq!(p.view(), View::Raw);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t.contains("enabled = false")
    ));
    // Turned back on: the chip the user had is back.
    p.configure(
        true,
        std::time::Duration::from_secs(10),
        hexe_core::render::Choices::default(),
        &mut cx,
    );
    assert_eq!(p.view(), View::Render);
}

#[test]
fn cycle_walks_the_alternatives_for_this_response_only() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    let alts = vec![("html.text", "HTML text"), (TEXT_ID, "Decoded body")];
    answer(&mut p, Ok(ready(alts.clone(), vec![])));
    let mut cx = ToolCx::default();
    assert!(p.run(RenderCmd::Cycle, &mut cx));
    // Shown was `body` (index 1): next wraps to `html.text`.
    assert_eq!(p.quick(), Some("html.text"));
    assert!(
        matches!(p.state(), State::Idle),
        "re-render asked (no engine)"
    );
    // A new response forgets the quick switch.
    p.set_subject(Some(&response("<p>z")), &mut cx);
    assert_eq!(p.quick(), None);
    // Only one renderer: a toast says so.
    let mut p = pending_pane(&msg);
    answer(&mut p, Ok(ready(vec![(TEXT_ID, "Decoded body")], vec![])));
    let mut cx = ToolCx::default();
    p.run(RenderCmd::Cycle, &mut cx);
    assert_eq!(p.quick(), None);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t == "Only Decoded body can show HTML here"
    ));
    // From Raw, cycle first shows the render.
    let mut p = RenderPane::default();
    p.set_subject(Some(&msg), &mut cx);
    p.run(RenderCmd::Cycle, &mut cx);
    assert_eq!(p.view(), View::Render);
}

#[test]
fn save_default_needs_the_matching_category() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    let mut cx = ToolCx::default();
    p.run(RenderCmd::SaveDefault(Category::Html), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t.starts_with("Show a rendered response first")
    ));
    answer(&mut p, Ok(ready(vec![(TEXT_ID, "Decoded body")], vec![])));
    p.run(RenderCmd::SaveDefault(Category::Pdf), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t == "The response shown is HTML, not PDF"
    ));
    // UX R2 request 1: the configured renderer is not written again (it
    // would pin `auto` to Decoded body once real renderers exist). QA-140:
    // with only one renderer there is nothing to cycle to, so the toast
    // names the sole renderer instead of advising `render.cycle`.
    p.run(RenderCmd::SaveDefault(Category::Html), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)]
            if t == "Decoded body is the only renderer in this build"
    ));
    // When other renderers exist, the `render.cycle` advice still stands.
    let mut p2 = pending_pane(&msg);
    answer(
        &mut p2,
        Ok(ready(
            vec![(TEXT_ID, "Decoded body"), ("html.text", "HTML text")],
            vec![],
        )),
    );
    let _ = cx.take_requests();
    p2.run(RenderCmd::SaveDefault(Category::Html), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::ToastWithKeys(t, _)]
            if t == "Already the HTML default · {render.cycle} picks another"
    ));
    // A quick-switch pick that fell back is not written either (it would
    // clobber the user's choice with the fallback).
    p.quick = Some("html.chromium".into());
    p.run(RenderCmd::SaveDefault(Category::Html), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t == "A fallback for Chromium · not saved"
    ));
    // QA-140: in Raw (a rendered response is not on screen) the cached
    // Ready state must not be read as "the default"; refuse like an empty
    // render instead.
    p.run(RenderCmd::ShowRaw, &mut cx);
    let _ = cx.take_requests();
    p.run(RenderCmd::SaveDefault(Category::Html), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t.starts_with("Show a rendered response first")
    ));
    p.run(RenderCmd::Cycle, &mut cx); // back to Render
    let _ = cx.take_requests();
    // Picked with the quick switch and shown: saved.
    p.quick = Some(TEXT_ID.into());
    p.run(RenderCmd::SaveDefault(Category::Html), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::SaveRenderDefault { category: Category::Html, choice }]
            if *choice == hexe_core::render::Choice::Renderer(TEXT_ID.into())
    ));
    assert_eq!(
        RenderPane::saved_toast(Category::RasterImage, "body"),
        "Images now renders with Decoded body by default · config.toml"
    );
}

#[test]
fn scrolling_is_bounded_and_keys_map() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    answer(&mut p, Ok(ready(vec![], vec![])));
    p.scroll_by(100);
    assert_eq!(p.scroll(), 2, "stops at the last line");
    p.scroll_by(-1);
    assert_eq!(p.scroll(), 1);
    assert!(scroll_action(&mut p, &Action::ScrollTop));
    assert_eq!(p.scroll(), 0);
    assert!(scroll_action(&mut p, &Action::PageDown));
    assert_eq!(p.scroll(), 2);
    assert!(!scroll_action(&mut p, &Action::Copy));
}

/// QA R2: a minified page is one long line; scrolling is by wrapped row,
/// so its end is reachable (it used to be by line: only the first screen
/// of a 16 KiB line could ever be seen).
#[test]
fn a_long_wrapped_line_scrolls_to_its_end() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    let long: String = (0..400).map(|i| format!("{i:04}|")).collect();
    let mut r = (*ready(vec![], vec!["a notice".into()])).clone();
    r.output = RenderOutput::Text(text(&[&long, "tail"]));
    answer(&mut p, Ok(Arc::new(r)));
    // The pane is 47 columns wide inside (see `draw`), 46 beside the scroll
    // bar (A3): the 2000-cell line wraps to 44 rows, after one notice row.
    let (screen, _) = draw(&p);
    assert!(screen.contains("⚠ a notice"), "{screen}");
    let rows = super::draw::line_rows(&text(&[&long]).lines[0], 46, false);
    assert_eq!(rows, 2000usize.div_ceil(46));
    p.scroll_to(false);
    assert_eq!((p.scroll(), p.scroll_row()), (2, 0), "last line");
    p.scroll_by(-1);
    assert_eq!((p.scroll(), p.scroll_row()), (1, rows - 1));
    let (screen, _) = draw(&p);
    assert!(screen.contains("0399|"), "the end of the line: {screen}");
    assert!(screen.contains("tail"), "{screen}");
    p.scroll_by(-(i32::try_from(rows).unwrap()));
    assert_eq!((p.scroll(), p.scroll_row()), (0, 0), "the notice row");
    p.scroll_by(-5);
    assert_eq!((p.scroll(), p.scroll_row()), (0, 0));
    // A narrower pane: positions past a line's rows are clamped on draw.
    p.scroll = 1;
    p.scroll_row = 10_000;
    let (screen, _) = draw(&p);
    assert!(screen.contains("tail"), "{screen}");
}

/// Rows break after a space (notices read as sentences), else at the cell
/// limit; counting and drawing agree.
#[test]
fn rows_wrap_at_words_then_cells() {
    use super::draw::{line_rows, visible_rows};
    let theme = crate::theme::Theme::dark();
    let t = text(&["aaa bbb ccc", "xxxxxxxxxx", " lead", "wide 漢字漢字", "ab "]);
    let rows = |i: usize, cols: u16| -> Vec<String> {
        let line = (std::borrow::Cow::Borrowed(&t.lines[i]), false);
        visible_rows(std::iter::once(line), 0, 0, cols, 20, &theme)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    };
    assert_eq!(rows(0, 7), ["aaa bbb ", "ccc"]);
    assert_eq!(rows(0, 5), ["aaa ", "bbb ", "ccc"]);
    assert_eq!(rows(4, 2), ["ab "]);
    assert_eq!(rows(1, 4), ["xxxx", "xxxx", "xx"]);
    assert_eq!(rows(2, 3), [" le", "ad"]);
    assert_eq!(rows(3, 6), ["wide ", "漢字漢", "字"]);
    for (i, cols) in [
        (0, 7),
        (0, 5),
        (1, 4),
        (2, 3),
        (3, 6),
        (4, 2),
        (0, 100),
        (1, 1),
    ] {
        assert_eq!(
            line_rows(&t.lines[i], cols, false),
            rows(i, cols).len(),
            "{i} at {cols}"
        );
    }
}

#[test]
fn the_spinner_ticks_only_while_shown_and_pending() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    let State::Pending { since, .. } = p.state else {
        panic!("pending");
    };
    assert_eq!(p.deadline(), Some(since + SPIN));
    assert!(!p.on_tick(since, &mut ToolCx::default()));
    assert!(p.on_tick(since + SPIN * 3, &mut ToolCx::default()));
    assert_eq!(p.spinner(), SPINNER[3]);
    let mut cx = ToolCx::default();
    p.run(RenderCmd::ShowRaw, &mut cx);
    assert_eq!(p.deadline(), None, "hidden: no ticks");
    p.run(RenderCmd::ShowRender, &mut cx);
    answer(&mut p, Ok(ready(vec![], vec![])));
    assert_eq!(p.deadline(), None);
}

// ---- snapshots -----------------------------------------------------------

/// Draws a 50-cell Response pane (border, chips, body) inside an 80×24
/// screen, as the Proxy history draws it.
fn draw(p: &RenderPane) -> (String, HitMap) {
    draw_with(p, image::ImageCx::default())
}

/// The frameless (lens) pane whose content area is the one the framed pane
/// `r` had (47 × 10 cells at (17, 4) for the usual 50 × 14 at (15, 2)): one
/// cell of padding on the left instead of a border and padding, no right
/// border column, no bottom border.
fn as_framed(r: Rect) -> Rect {
    Rect::new(r.x + 1, r.y, r.width - 2, r.height - 1)
}

/// [`draw`] with pictures drawn from `images` (R3).
fn draw_with(p: &RenderPane, images: image::ImageCx<'_>) -> (String, HitMap) {
    draw_in(p, images, as_framed(Rect::new(15, 2, 50, 14)))
}

/// [`draw_with`] with the pane at `rect` of the 80 × 24 screen.
fn draw_in(p: &RenderPane, images: image::ImageCx<'_>, rect: Rect) -> (String, HitMap) {
    let (buf, hits) = draw_buf(p, images, rect);
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut skip = 0;
        for x in 0..buf.area.width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let sym = buf[(x, y)].symbol();
            skip = unicode_width::UnicodeWidthStr::width(sym).saturating_sub(1);
            out.push_str(sym);
        }
        out.push('\n');
    }
    (out, hits)
}

/// [`draw_in`], as the frame's cells (their colours too).
fn draw_buf(
    p: &RenderPane,
    images: image::ImageCx<'_>,
    rect: Rect,
) -> (ratatui::buffer::Buffer, HitMap) {
    let km = Keymap::defaults().unwrap();
    let theme = crate::theme::Theme::dark();
    let cx = RenderCx {
        theme: &theme,
        labels: crate::keymap::label::Labeler::new(&km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: Values {
            listener: "",
            config_dir: "",
            proxy_status: "",
            cert_url: "",
            ca_path: "",
            proxy_down: None,
        },
        images,
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
        side_page: false,
        rail: false,
    };
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut hits = HitMap::new();
    term.draw(|f| {
        let block = pane_block("Response · 200 · 1 KiB", true, &theme);
        let inner = block.inner(rect);
        f.render_widget(block, rect);
        chips_on_rule(p, rect, f, &mut hits, &theme);
        if p.rendering() {
            let content = Rect {
                x: inner.x + 1,
                width: inner.width - 1,
                ..inner
            };
            body(p, content, &[Context::Editor], f, &mut hits, &cx, OWNER);
        }
    })
    .unwrap();
    (term.backend().buffer().clone(), hits)
}

/// The harness's chips: right-aligned on the pane's header rule, one cell
/// from its right end (a host tool places them after its title; the
/// chips themselves are what these tests draw).
fn chips_on_rule(
    p: &RenderPane,
    rect: Rect,
    frame: &mut ratatui::Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    let right = rect.right().saturating_sub(2);
    let x = right.saturating_sub(CHIPS_WIDTH);
    chips(p, x, rect.y, right, frame, hits, theme);
}

/// Audit D7, R11: after a resize the old encoding stays on screen at its
/// own size, cut off at the new rect (half blocks in the frame, that part
/// of the kitty picture placed by the terminal layer), until the new one
/// lands. The spinner is only for a response that never had a picture,
/// and another response never shows this one's.
#[test]
fn a_resized_picture_keeps_the_old_encoding_until_the_new_one_lands() {
    use hexe_core::render::GraphicsProtocol as G;
    let mut p = picture_pane(picture(240, 120));
    let mut store = image::ImageStore::default();
    let mode = image::ImageMode {
        protocol: G::Kitty,
        ..image::ImageMode::default()
    };
    fn cx(store: &image::ImageStore, mode: image::ImageMode) -> image::ImageCx<'_> {
        image::ImageCx {
            store: Some(store),
            mode,
            notice: None,
            ..Default::default()
        }
    }
    let screen_area = Rect::new(0, 0, 80, 24);
    // Never drawn: the spinner.
    let (screen, hits) = draw_with(&p, cx(&store, mode));
    assert!(screen.contains("Scaling the picture…"), "{screen}");
    assert!(hits.images()[0].spinning() && hits.images()[0].wanted());
    image::encode_all(&mut store, &hits);
    let (_, hits) = draw_with(&p, cx(&store, mode));
    let first = hits.images()[0].clone();
    assert!(first.ready && first.stale.is_none());
    assert_eq!((first.key.cols, first.key.rows), (24, 6));
    let id = store.get(&first.key).and_then(|e| e.kitty_id).unwrap();
    let mut layer = image::layer::ImageLayer::default();
    let mut out = Vec::new();
    layer
        .sync(screen_area, hits.images(), &store, &mut out)
        .unwrap();
    // The pane shrinks: the new size is not encoded yet.
    let small = Rect::new(15, 2, 20, 9);
    let (screen, hits) = draw_in(&p, cx(&store, mode), small);
    assert!(!screen.contains("Scaling"), "{screen}");
    let [now] = hits.images() else {
        panic!("one placement: {:?}", hits.images());
    };
    assert!(!now.ready && now.wanted() && !now.spinning());
    assert_ne!(now.key, first.key, "a new size is asked for");
    let stale = now.stale.clone().expect("the old encoding stands in");
    assert_eq!(stale.key, first.key);
    assert!(stale.pixels);
    assert_eq!(stale.rect.intersection(now.rect), stale.rect, "inside it");
    // Cut off, not scaled: as many of its 24 × 6 cells as the rect holds.
    assert_eq!(
        (stale.rect.width, stale.rect.height),
        (now.rect.width.min(24), now.rect.height.min(6))
    );
    assert!(stale.rect.width < 24, "the pane is narrower than it");
    // Its half blocks are in the frame, in the new rect.
    let rows: Vec<&str> = screen.lines().collect();
    let row = rows[usize::from(stale.rect.y)];
    let cells: String = row
        .chars()
        .skip(usize::from(stale.rect.x))
        .take(usize::from(stale.rect.width))
        .collect();
    assert_eq!(cells, "▀".repeat(usize::from(stale.rect.width)), "{screen}");
    // The terminal layer places that part of the old picture: the pixels
    // under those cells (10 × 20 px each), over those cells.
    out.clear();
    assert!(layer
        .sync(screen_area, hits.images(), &store, &mut out)
        .unwrap());
    let wire = String::from_utf8_lossy(&out).into_owned();
    assert!(wire.contains(&format!("\x1b[{};{}H", stale.rect.y + 1, stale.rect.x + 1)));
    assert!(
        wire.contains(&format!(
            "i={id},w={},h={},c={},r={},C=1",
            u32::from(stale.rect.width) * 10,
            u32::from(stale.rect.height) * 20,
            stale.rect.width,
            stale.rect.height
        )),
        "{:.120}",
        wire
    );
    // Drawn again while waiting: nothing is written twice.
    let (_, hits) = draw_in(&p, cx(&store, mode), small);
    out.clear();
    assert!(!layer
        .sync(screen_area, hits.images(), &store, &mut out)
        .unwrap());
    // The new encoding lands: it replaces the old picture.
    image::encode_all(&mut store, &hits);
    let (_, hits) = draw_in(&p, cx(&store, mode), small);
    assert!(hits.images()[0].ready && hits.images()[0].stale.is_none());
    out.clear();
    assert!(layer
        .sync(screen_area, hits.images(), &store, &mut out)
        .unwrap());
    let wire = String::from_utf8_lossy(&out).into_owned();
    assert!(wire.contains(&format!("a=d,d=I,i={id}")), "old one deleted");
    assert_eq!(layer.shown(), 1);
    // A re-render of the same response (new settings) keeps it too, under
    // the status row.
    p.state = State::Pending {
        request: 9,
        since: Instant::now(),
    };
    let (screen, hits) = draw_in(&p, cx(&store, mode), small);
    assert!(screen.contains("Rendering"), "{screen}");
    let [held] = hits.images() else {
        panic!("one placement: {:?}", hits.images());
    };
    assert!(!held.ready && !held.wanted() && !held.spinning());
    assert!(screen.contains('▀'), "{screen}");
    // Another response: nothing of this one is shown.
    let mut tcx = ToolCx::default();
    p.set_subject(Some(&png_response(2, 2)), &mut tcx);
    assert!(p.last_picture().is_none());
}

/// How pictures are drawn on a terminal speaking `protocol` (10 × 20 px
/// cells), from `store`.
fn images_for(
    store: &image::ImageStore,
    protocol: hexe_core::render::GraphicsProtocol,
) -> image::ImageCx<'_> {
    image::ImageCx {
        store: Some(store),
        mode: image::ImageMode {
            protocol,
            ..image::ImageMode::default()
        },
        notice: None,
        ..Default::default()
    }
}

/// R6, R11: coming back to a tab whose pane kept its size draws the
/// picture from the store in the first frame: nothing is encoded again
/// and no older picture or spinner stands in.
#[test]
fn a_tab_return_with_the_same_rect_reuses_the_encoding() {
    use hexe_core::render::GraphicsProtocol as G;
    for protocol in [G::Kitty, G::Sixel, G::Iterm2, G::Halfblocks] {
        let mut p = picture_pane(picture(240, 120));
        let mut store = image::ImageStore::default();
        let screen_area = Rect::new(0, 0, 80, 24);
        let (_, hits) = draw_with(&p, images_for(&store, protocol));
        image::encode_all(&mut store, &hits);
        let (before, hits) = draw_with(&p, images_for(&store, protocol));
        let first = hits.images()[0].clone();
        assert!(first.ready, "{protocol:?}");
        let mut layer = image::layer::ImageLayer::default();
        let mut shown = Vec::new();
        layer
            .sync(screen_area, hits.images(), &store, &mut shown)
            .unwrap();
        let held = store.len();
        // Away: the tool is hidden and the other tab's frame has no picture.
        let mut tcx = ToolCx::default();
        p.on_hidden(&mut tcx);
        let mut out = Vec::new();
        layer.sync(screen_area, &[], &store, &mut out).unwrap();
        assert_eq!(layer.shown(), 0);
        // Back, the same rect: the first frame is the picture.
        p.attach(&mut tcx);
        let (screen, hits) = draw_with(&p, images_for(&store, protocol));
        let [back] = hits.images() else {
            panic!("one placement: {:?}", hits.images());
        };
        assert_eq!(screen, before, "{protocol:?}: the frame it left");
        assert!(back.ready && !back.wanted() && !back.spinning());
        assert!(back.stale.is_none(), "{protocol:?}: nothing stands in");
        assert_eq!((back.key, back.rect), (first.key, first.rect));
        // Nothing to encode: no job is asked for.
        assert_eq!(hits.images().iter().filter(|p| p.wanted()).count(), 0);
        image::encode_all(&mut store, &hits);
        assert_eq!(store.len(), held, "{protocol:?}");
        assert!(!store.is_pending(first.key.id));
        // The terminal layer writes the stored bytes again, as they were.
        out.clear();
        let wrote = layer
            .sync(screen_area, hits.images(), &store, &mut out)
            .unwrap();
        assert_eq!(wrote, protocol != G::Halfblocks, "{protocol:?}");
        assert_eq!(out, shown, "{protocol:?}: the cached encoding");
    }
}

/// Draws `p`'s body into a bare `w × h` area (no pane block), for the
/// narrow / short cases (QA-141, QA-161).
fn draw_body(p: &RenderPane, images: image::ImageCx<'_>, w: u16, h: u16) -> String {
    let km = Keymap::defaults().unwrap();
    let theme = crate::theme::Theme::dark();
    let cx = RenderCx {
        theme: &theme,
        labels: crate::keymap::label::Labeler::new(&km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: Values {
            listener: "",
            config_dir: "",
            proxy_status: "",
            cert_url: "",
            ca_path: "",
            proxy_down: None,
        },
        images,
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
        side_page: false,
        rail: false,
    };
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    let mut hits = HitMap::new();
    term.draw(|f| {
        if p.rendering() {
            body(
                p,
                Rect::new(0, 0, w, h),
                &[Context::Editor],
                f,
                &mut hits,
                &cx,
                OWNER,
            );
        }
    })
    .unwrap();
    let buf = term.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

/// A tabular (hex) text output.
fn tabular(lines: &[&str]) -> StyledText {
    let mut t = text(lines);
    t.tabular = true;
    t
}

/// QA-141: a hex (tabular) row stays on one screen row in a narrow pane —
/// clipped, never wrapped mid-row — and scrolling counts it as one row.
#[test]
fn tabular_hex_rows_do_not_wrap() {
    use super::draw::{line_rows, visible_rows};
    let theme = crate::theme::Theme::dark();
    let hex = "00000000  00 01 02 03 04 05 06 07  08 09 0a 0b 0c 0d 0e 0f  |................|";
    let t = text(&[hex]);
    // Wrapped, this 77-cell row takes more than one row at 40 cells;
    // tabular, it is always one.
    assert!(line_rows(&t.lines[0], 40, false) > 1);
    assert_eq!(line_rows(&t.lines[0], 40, true), 1);
    let rows = visible_rows(
        std::iter::once((std::borrow::Cow::Borrowed(&t.lines[0]), true)),
        0,
        0,
        40,
        20,
        &theme,
    );
    assert_eq!(rows.len(), 1, "one clipped row");
    let drawn: String = rows[0].spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(
        drawn, hex,
        "the whole row is on one line (the pane clips it)"
    );

    // End to end: a pane of hex rows drawn narrow keeps each row intact.
    let msg = response("x");
    let mut p = RenderPane::default();
    let mut r = (*ready(vec![], vec![])).clone();
    r.output = RenderOutput::Text(tabular(&[hex, hex]));
    p.show_for_test(&msg, State::Ready(Arc::new(r)));
    let screen = draw_body(&p, image::ImageCx::default(), 40, 6);
    // No `|` ASCII column lands on its own row (which a mid-row wrap does).
    for line in screen.lines() {
        let t = line.trim_end();
        assert!(
            !(t.starts_with('|') || t.starts_with("0f")),
            "a hex row wrapped: {t:?}"
        );
    }
}

/// QA-161: a picture in a pane too short to draw it shows a one-line hint
/// (its size and how to reach the raw response), not a bare header.
#[test]
fn a_short_pane_hints_instead_of_a_blank_picture() {
    let msg = response("x");
    let mut p = RenderPane::default();
    p.show_for_test(
        &msg,
        State::Ready(Arc::new(super::picture_render(640, 480))),
    );
    let screen = draw_body(&p, image::ImageCx::default(), 60, 2);
    assert!(screen.contains("640 × 480 px"), "{screen}");
    assert!(screen.contains("too short"), "{screen}");
}

#[test]
fn snapshot_chips_raw() {
    let mut p = RenderPane::default();
    p.set_subject(Some(&response("<p>x")), &mut ToolCx::default());
    let (screen, hits) = draw(&p);
    insta::assert_snapshot!("render_chips_raw_80x24", screen);
    // Both chips are buttons.
    let at = |x: u16| hits.hit(x, 2).cloned();
    assert_eq!(
        at(51),
        Some(crate::hit::HitTarget::Button(Box::new(Action::Render(
            RenderCmd::ShowRaw
        ))))
    );
    assert_eq!(
        at(58),
        Some(crate::hit::HitTarget::Button(Box::new(Action::Render(
            RenderCmd::ShowRender
        ))))
    );
}

#[test]
fn snapshot_render_pending() {
    let p = pending_pane(&response("<p>x"));
    insta::assert_snapshot!("render_pending_80x24", draw(&p).0);
}

#[test]
fn snapshot_render_ready_with_a_notice() {
    let mut p = pending_pane(&response("<p>x"));
    answer(
        &mut p,
        Ok(ready(
            vec![("html.text", "HTML text"), (TEXT_ID, "Decoded body")],
            vec![
                "Content-Type says image/png; the bytes look like HTML".into(),
                "Decoded body is over 32 MiB; cut there".into(),
            ],
        )),
    );
    // UX R2 request 2: each notice is its own wrapped row, warnings then
    // build notes, above the output.
    if let State::Ready(r) = &mut p.state {
        Arc::make_mut(r).build_notes =
            vec!["HTML preview isn't in this build · showing the decoded body".into()];
    }
    let (screen, hits) = draw(&p);
    assert!(screen.contains("⚠ Content-Type says"), "{screen}");
    assert!(!screen.contains("(+1)"), "{screen}");
    insta::assert_snapshot!("render_ready_80x24", screen);
    // The renderer name cycles on click.
    assert_eq!(
        hits.hit(31, 3).cloned(),
        Some(crate::hit::HitTarget::Button(Box::new(Action::Render(
            RenderCmd::Cycle
        ))))
    );
}

#[test]
fn snapshot_render_failed() {
    let mut p = pending_pane(&response("<p>x"));
    answer(
        &mut p,
        Err(RenderFailure {
            category: Some(Category::Html),
            message: "Rendering HTML is off · [render.renderer] html = \"off\"".into(),
            alternatives: vec![(TEXT_ID, "Decoded body")],
            renderer: None,
        }),
    );
    insta::assert_snapshot!("render_failed_80x24", draw(&p).0);
}

/// QA-CQ2-T4: a PDF the worker cannot parse (a truncated file: the worker
/// answers `Error`, `tests/pdf_worker.rs`) is not an empty pane: the view
/// names the renderer and the reason, also in a pane a few rows high.
#[test]
fn a_failed_pdf_render_says_why_in_the_view() {
    let truncated = {
        let whole = "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
                     2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n";
        &whole[..whole.len() / 2]
    };
    let mut p = pending_pane(&response(truncated));
    answer(
        &mut p,
        Err(RenderFailure {
            category: Some(Category::Pdf),
            message: "could not parse the PDF".into(),
            alternatives: vec![("pdf.text", "PDF text"), (TEXT_ID, "Decoded body")],
            renderer: Some("PDF (hayro)"),
        }),
    );
    let screen = draw(&p).0;
    assert!(screen.contains("PDF (hayro)"), "{screen}");
    assert!(screen.contains("✗ could not parse the PDF"), "{screen}");
    for h in [3u16, 4, 6, 10] {
        let body = draw_body(&p, image::ImageCx::default(), 60, h);
        assert!(
            body.contains("✗ could not parse the PDF"),
            "{h} rows:\n{body}"
        );
    }
}

/// R5 MUST#2: a pending render names the renderer and shows elapsed vs
/// the hard timeout.
#[test]
fn snapshot_render_pending_named() {
    let mut p = pending_pane(&response("<p>x"));
    p.pending_for_test("Chromium", 4, 10);
    let (screen, _) = draw(&p);
    assert!(
        screen.contains("Rendering with Chromium… 4s / 10s"),
        "{screen}"
    );
    insta::assert_snapshot!("render_pending_chromium_80x24", screen);
}

/// QA-620: `[render.renderer] html = "html.chromium"` names the pinned
/// renderer in a *fresh* render's pending label (no quick pick, nothing
/// drawn before). `auto`, a different category and a content-encoded body
/// all stay a bare `Rendering…`, since the engine resolves/classifies
/// those (we never guess a renderer the engine has not chosen).
#[test]
fn qa620_a_pinned_renderer_is_named_in_a_fresh_pending_label() {
    let mut cx = ToolCx::default();
    let mut pinned = Choices::default();
    pinned.set(Category::Html, Choice::Renderer("html.chromium".into()));
    let mut p = RenderPane::default();
    p.configure(true, Duration::from_secs(6), pinned, &mut cx);
    // A fresh HTML response: the pending label names Chromium.
    let html = Subject {
        message: response("<p>x"),
        url: None,
    };
    assert_eq!(p.pinned_name(&html).as_deref(), Some("Chromium"));
    // A body of another category (classified, not by the header) keeps the
    // bare label, as the HTML pin does not apply to it.
    let other = Subject {
        message: response("hello, world — plain text"),
        url: None,
    };
    assert_eq!(p.pinned_name(&other), None);
    // A content-encoded body is left unnamed: the engine classifies the
    // decoded bytes, so we do not guess from the still-encoded body.
    let encoded = Subject {
        message: HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip\r\n\r\n\x1f\x8b\x08\x00"
                .to_vec(),
        ),
        url: None,
    };
    assert_eq!(p.pinned_name(&encoded), None);
    // Pure `auto` (the default) stays bare too.
    let mut auto = RenderPane::default();
    auto.configure(true, Duration::from_secs(6), Choices::default(), &mut cx);
    assert_eq!(auto.pinned_name(&html), None);
}

/// R5 MUST#3 / QA-541: the Chromium-unavailable reason stays a visible
/// warning row while the fallback renderer is shown (even under auto).
#[test]
fn snapshot_render_chromium_unavailable() {
    let mut p = pending_pane(&response("<p>x"));
    let mut r = ready(
        vec![("html.text", "HTML text"), (TEXT_ID, "Decoded body")],
        vec!["Chromium unavailable (chromium not found) · showing HTML text".into()],
    );
    Arc::make_mut(&mut r).renderer_name = "HTML text";
    answer(&mut p, Ok(r));
    let (screen, _) = draw(&p);
    assert!(
        screen.contains("⚠ Chromium unavailable (chromium not found)"),
        "{screen}"
    );
    insta::assert_snapshot!("render_chromium_unavailable_80x24", screen);
}

/// R5 MUST#2 / QA-542: a pinned Chromium render that timed out names the
/// renderer in the header and shows the timeout text.
#[test]
fn snapshot_render_chromium_timeout() {
    let mut p = pending_pane(&response("<p>x"));
    answer(
        &mut p,
        Err(RenderFailure {
            category: Some(Category::Html),
            message: "render timed out after 30 s".into(),
            alternatives: vec![("html.text", "HTML text"), (TEXT_ID, "Decoded body")],
            renderer: Some("Chromium"),
        }),
    );
    let (screen, _) = draw(&p);
    assert!(screen.contains("HTML · Chromium"), "{screen}");
    assert!(screen.contains("✗ render timed out after 30 s"), "{screen}");
    insta::assert_snapshot!("render_chromium_timeout_80x24", screen);
}

#[test]
fn snapshot_render_waiting_for_the_engine() {
    let mut p = RenderPane::default();
    let mut cx = ToolCx::default();
    p.set_subject(Some(&response("<p>x")), &mut cx);
    p.run(RenderCmd::ShowRender, &mut cx);
    assert!(matches!(p.state(), State::Idle));
    insta::assert_snapshot!("render_no_engine_80x24", draw(&p).0);
}

// ---- engine ----------------------------------------------------------------

/// W1 pattern: the reply carries the request id it answers; a pane takes
/// only its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn engine_round_trip_by_request_id() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut cx = ToolCx::new(Some(handle.clone()));
    let mut p = RenderPane::default();
    p.set_subject(Some(&response("<!doctype html><h1>hi</h1>")), &mut cx);
    p.run(RenderCmd::ShowRender, &mut cx);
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
    let State::Ready(r) = p.state() else {
        panic!("ready: {:?}", p.state());
    };
    assert_eq!(r.category, Category::Html);
    assert_eq!(r.renderer, "html.text");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A pane that moves on cancels its request: no answer comes for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn superseded_requests_are_cancelled() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut cx = ToolCx::new(Some(handle.clone()));
    let mut p = RenderPane::default();
    p.run(RenderCmd::ShowRender, &mut cx);
    p.set_subject(Some(&response(&"a".repeat(200_000))), &mut cx);
    let State::Pending { request: first, .. } = p.state else {
        panic!("pending");
    };
    p.set_subject(Some(&response("<p>second")), &mut cx);
    let State::Pending {
        request: second, ..
    } = p.state
    else {
        panic!("pending");
    };
    assert_ne!(first, second);
    rig.wait_for(
        "second rendered",
        |n| matches!(n, EngineNotice::Rendered { request, .. } if *request == second),
    )
    .await;
    // Give a late answer to `first` a moment to show up, then check.
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(n) = rig.rx.try_recv() {
        rig.seen.push(n);
    }
    assert!(
        !rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::Rendered { request, .. } if *request == first)),
        "cancelled request answered"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// R5 QA-543: leaving the tab (`on_hidden`) cancels an in-flight render
/// so it does not keep running unseen; returning (`attach`) renders again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leaving_the_tab_cancels_the_render() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut cx = ToolCx::new(Some(handle.clone()));
    let mut p = RenderPane::default();
    p.run(RenderCmd::ShowRender, &mut cx);
    // QA-ST5-01: hold both render slots, so the request below cannot start
    // until they are released. The cancel then lands while it waits (its
    // token is already cancelled when a slot frees, so no answer can
    // follow either way) — deterministically, not on wall time.
    let gate1 = handle.hold_render_slot().await;
    let gate2 = handle.hold_render_slot().await;
    p.set_subject(Some(&response(&"a".repeat(200_000))), &mut cx);
    let State::Pending { request: first, .. } = p.state else {
        panic!("pending");
    };
    // The tab is left: the render is cancelled and the pane goes idle.
    p.on_hidden(&mut cx);
    assert!(matches!(p.state, State::Idle));
    // Returning to the tab renders it again, a fresh request.
    p.attach(&mut cx);
    let State::Pending {
        request: second, ..
    } = p.state
    else {
        panic!("re-render on return");
    };
    assert_ne!(first, second);
    // Release the slots: the cancelled request never starts, the fresh one
    // renders and answers.
    drop(gate1);
    drop(gate2);
    rig.wait_for(
        "re-rendered",
        |n| matches!(n, EngineNotice::Rendered { request, .. } if *request == second),
    )
    .await;
    while let Ok(n) = rig.rx.try_recv() {
        rig.seen.push(n);
    }
    assert!(
        !rig.seen
            .iter()
            .any(|n| matches!(n, EngineNotice::Rendered { request, .. } if *request == first)),
        "the cancelled render answered"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// R2 hot reload: a changed `[render]` reaches the engine (cache emptied,
/// settings clamped) and every pane renders again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn config_reload_invalidates_the_cache() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut state = crate::app::AppState::new(Keymap::defaults().unwrap());
    state.attach_engine(handle.clone());
    let svc = handle.render_service();
    // One render in the cache.
    let mut cx = ToolCx::new(Some(handle.clone()));
    let mut p = RenderPane::default();
    p.run(RenderCmd::ShowRender, &mut cx);
    p.set_subject(Some(&response("<p>cached")), &mut cx);
    rig.wait_for("rendered", |n| matches!(n, EngineNotice::Rendered { .. }))
        .await;
    assert_eq!(svc.cache_usage().0, 1);
    let generation = svc.generation();

    // The same config again: nothing changes.
    let dir = tempfile::tempdir().unwrap();
    let config = crate::config::load(dir.path()).unwrap();
    state.handle_config_event(crate::config::ConfigEvent::Reloaded(Arc::new(config)));
    assert_eq!(svc.generation(), generation);
    assert_eq!(svc.cache_usage().0, 1);

    // A changed one: cache emptied, limits clamped, a warning toast.
    std::fs::write(
        dir.path().join("config.toml"),
        "[render.renderer]\nhtml = \"off\"\n[render.pdf]\nmax_pages = 500\n",
    )
    .unwrap();
    let config = crate::config::load(dir.path()).unwrap();
    assert!(config.warnings.iter().any(|w| w
        .message
        .contains("max_pages = 500 is over the hard maximum 20")));
    state.handle_config_event(crate::config::ConfigEvent::Reloaded(Arc::new(config)));
    assert!(svc.generation() > generation);
    assert_eq!(svc.cache_usage(), (0, 0));
    assert_eq!(svc.settings().limits.pdf_max_pages, 20);
    assert_eq!(svc.settings().renderer.html, hexe_core::render::Choice::Off);
    // The pane (as tools do from `render_config`) renders again and now
    // hears that HTML is off.
    p.configure(
        true,
        std::time::Duration::from_secs(10),
        hexe_core::render::Choices::default(),
        &mut cx,
    );
    let State::Pending { request, .. } = p.state else {
        panic!("re-render asked");
    };
    let n = rig
        .wait_for(
            "re-rendered",
            |n| matches!(n, EngineNotice::Rendered { request: r, .. } if *r == request),
        )
        .await;
    p.on_engine(&n);
    assert!(
        matches!(p.state(), State::Failed(f) if f.message.contains("is off")),
        "{:?}",
        p.state()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Config that tries to switch isolation off is reported and changes
/// nothing (design §5, R9 groundwork).
#[test]
fn isolation_keys_in_config_only_warn() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        "[render.chromium]\nno_sandbox = true\nextra_args = [\"--no-sandbox\"]\n[render]\njavascript = true\n",
    )
    .unwrap();
    let config = crate::config::load(dir.path()).unwrap();
    let msgs: Vec<&str> = config.warnings.iter().map(|w| w.message.as_str()).collect();
    assert_eq!(msgs.len(), 3, "{msgs:#?}");
    assert!(
        msgs.iter().all(|m| m.contains("cannot be configured")),
        "{msgs:#?}"
    );
    assert_eq!(
        config.settings.render.resolve().0,
        crate::config::render::RenderOptions::default()
    );
}

// ---- pictures (R3) -------------------------------------------------------

/// A response whose body is a `w × h` PNG of one colour.
fn png_response(w: u32, h: u32) -> HttpMessage {
    let img = ::image::RgbaImage::from_pixel(w, h, ::image::Rgba([200, 40, 40, 255]));
    let mut png = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut png),
        ::image::ImageFormat::Png,
    )
    .unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
        png.len()
    )
    .into_bytes();
    raw.extend_from_slice(&png);
    HttpMessage::response(raw)
}

fn picture(w: u32, h: u32) -> Arc<Rendered> {
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let v = u8::try_from((x * 255) / w.max(1)).unwrap_or(255);
            let r = if y < h / 2 { 255 } else { v };
            rgba.extend_from_slice(&[r, v, 255 - v, 255]);
        }
    }
    Arc::new(Rendered {
        category: Category::RasterImage,
        renderer: "image",
        renderer_name: "Image",
        output: RenderOutput::Pixels(hexe_core::render::PixelPage {
            id: 42,
            width: w,
            height: h,
            rgba,
            format: "PNG",
            source: (w, h),
            text_not_drawn: false,
            page: None,
        }),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![("image", "Image"), (TEXT_ID, "Decoded body")],
        decoded_len: 0,
        width: None,
    })
}

fn picture_pane(r: Arc<Rendered>) -> RenderPane {
    let mut p = pending_pane(&png_response(1, 1));
    answer(&mut p, Ok(r));
    p
}

#[test]
fn a_picture_waits_for_its_encoding_then_draws_half_blocks() {
    let p = picture_pane(picture(24, 12));
    let mut store = image::ImageStore::default();
    let mode = image::ImageMode::default();
    let (screen, hits) = draw_with(
        &p,
        image::ImageCx {
            store: Some(&store),
            mode,
            notice: None,
            ..Default::default()
        },
    );
    insta::assert_snapshot!("render_picture_scaling_80x24", screen);
    let [want] = hits.images() else {
        panic!("one placement: {:?}", hits.images());
    };
    assert!(!want.ready);
    // Fitted (24 × 12 px as half blocks is 24 × 6 cells) and centred.
    assert_eq!((want.key.cols, want.key.rows), (24, 6));
    // The encode job's work, done here synchronously.
    let page = want.source.page().unwrap();
    store.start(want.key);
    assert!(store.finish(want.key, Some(Arc::new(image::encode(page, &want.key)))));
    let (screen, hits) = draw_with(
        &p,
        image::ImageCx {
            store: Some(&store),
            mode,
            notice: Some(image::NOT_COMPILED),
            ..Default::default()
        },
    );
    insta::assert_snapshot!("render_picture_halfblocks_80x24", screen);
    assert!(hits.images()[0].ready);
    assert!(screen.contains("PNG · 24 × 12 px · builtin · halfblocks"));
    assert!(screen.contains("ratatui-image isn't in this build"));
}

#[test]
fn a_picture_without_a_store_says_its_size() {
    let p = picture_pane(picture(3, 2));
    let (screen, hits) = draw(&p);
    assert!(screen.contains("3 × 2 px"), "{screen}");
    assert!(hits.images().is_empty());
}

/// End to end through the real engine: a PNG response renders as pixels,
/// the frame asks for an encoding, the engine's encode job answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_png_renders_and_encodes_off_the_ui_thread() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut cx = ToolCx::new(Some(handle.clone()));
    let mut p = RenderPane::default();
    p.set_subject(Some(&png_response(8, 4)), &mut cx);
    p.run(RenderCmd::ShowRender, &mut cx);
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
    let State::Ready(r) = p.state() else {
        panic!("ready: {:?}", p.state());
    };
    assert_eq!((r.category, r.renderer), (Category::RasterImage, "image"));
    let mut store = image::ImageStore::default();
    let mode = image::ImageMode {
        protocol: hexe_core::render::GraphicsProtocol::Kitty,
        ..image::ImageMode::default()
    };
    let (_, hits) = draw_with(
        &p,
        image::ImageCx {
            store: Some(&store),
            mode,
            notice: None,
            ..Default::default()
        },
    );
    let want = hits.images()[0].clone();
    store.start(want.key);
    handle.encode_image(want.key, want.source.clone());
    let n = rig
        .wait_for("encoded", |n| {
            matches!(n, EngineNotice::ImageEncoded { .. })
        })
        .await;
    let EngineNotice::ImageEncoded { key, result } = n else {
        unreachable!()
    };
    assert_eq!(key, want.key);
    let enc = result.expect("encoded");
    assert!(enc
        .escape
        .as_deref()
        .is_some_and(|e| e.starts_with(b"\x1b_G")));
    assert!(store.finish(key, Some(enc)));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// UX R3 fix-now requests 1 to 5.
mod ux_r3;

/// R4: HTML text and source.
mod html_r4;

/// R5: page screenshots (html.chromium).
mod chromium_r5;

/// R7: PDF page count and reduced-isolation notices, worker spawn failure.
mod pdf_r7;

/// QA E6: a new response, a finished re-render and a config reload each
/// clear the text selection (and its `ch sel` count).
#[test]
fn the_selection_is_cleared_when_the_response_changes() {
    let mut p = RenderPane::default();
    let msg = response("<p>x");
    let select = |p: &mut RenderPane| {
        p.show_for_test(&msg, State::Ready(ready(Vec::new(), Vec::new())));
        p.set_text_area(Rect::new(0, 0, 40, 10));
        p.select_all();
        assert!(p.selection().is_some());
        assert_eq!(p.selected_chars(), Some(15 + 1 + 20 + 1 + 32));
    };
    select(&mut p);
    p.set_subject(Some(&response("<p>y")), &mut ToolCx::default());
    assert_eq!(p.selection(), None);
    assert_eq!(p.selected_chars(), None);
    select(&mut p);
    p.configure(
        true,
        std::time::Duration::from_secs(10),
        hexe_core::render::Choices::default(),
        &mut ToolCx::default(),
    );
    assert_eq!(p.selection(), None);
    // The same response shown again keeps it.
    select(&mut p);
    p.set_subject(Some(&msg), &mut ToolCx::default());
    assert!(p.selection().is_some());
}

/// QA E6: Select all takes the body lines only; a render with notices and
/// no text (a picture) selects nothing and clears an old selection.
#[test]
fn select_all_takes_the_body_only() {
    let mut p = RenderPane::default();
    let msg = response("<p>x");
    let r = ready(Vec::new(), vec!["a warning".into()]);
    p.show_for_test(&msg, State::Ready(r));
    p.select_all();
    assert_eq!(
        p.selected_text().as_deref(),
        Some("<!doctype html>\n<title>Login</title>\n<form action=/login method=post>")
    );
    let mut pic = super::picture_render(4, 2);
    pic.notes = vec!["a warning".into()];
    p.show_for_test(&msg, State::Ready(Arc::new(pic)));
    p.select_all();
    assert_eq!(p.selection(), None);
    assert!(!p.has_body_text());
    // Before a render: nothing either.
    p.show_for_test(&msg, State::Idle);
    p.select_all();
    assert_eq!(p.selection(), None);
}
/// Renderer audit run 3, S3: a kitty picture shown through placeholder
/// cells (inside tmux, or `[render] kitty_placeholders`) is cropped after
/// a shrink, not squeezed. Its virtual placement stays the box it was
/// made for; the frame holds the placeholder cells of the old picture's
/// top-left part, numbered from its own corner, so the terminal draws
/// those parts at the old scale. Nothing is transmitted again.
#[test]
fn a_placeholder_picture_is_cropped_by_its_cells_after_a_shrink() {
    use super::image::placeholder;
    use hexe_core::render::GraphicsProtocol as G;
    let p = picture_pane(picture(240, 120));
    let mut store = image::ImageStore::default();
    let mode = image::ImageMode {
        protocol: G::Kitty,
        tmux: true,
        placeholders: true,
        ..image::ImageMode::default()
    };
    fn cx(store: &image::ImageStore, mode: image::ImageMode) -> image::ImageCx<'_> {
        image::ImageCx {
            store: Some(store),
            mode,
            ..Default::default()
        }
    }
    let screen_area = Rect::new(0, 0, 80, 24);
    let (_, hits) = draw_with(&p, cx(&store, mode));
    image::encode_all(&mut store, &hits);
    let (_, hits) = draw_with(&p, cx(&store, mode));
    let first = hits.images()[0].clone();
    assert!(first.ready);
    assert_eq!((first.key.cols, first.key.rows), (24, 6));
    let id = store.get(&first.key).and_then(|e| e.kitty_id).unwrap();
    let mut layer = image::layer::ImageLayer::default();
    let mut out = Vec::new();
    assert!(layer
        .sync_virtual(screen_area, hits.images(), &store, &mut out)
        .unwrap());
    let sent = String::from_utf8_lossy(&out).into_owned();
    assert!(
        sent.contains(&format!("i={id},c=24,r=6,C=1")),
        "{sent:.120}"
    );
    // The pane shrinks: the new size is not encoded yet.
    let small = Rect::new(15, 2, 20, 9);
    let (screen, hits) = draw_in(&p, cx(&store, mode), small);
    let [now] = hits.images() else {
        panic!("one placement: {:?}", hits.images());
    };
    assert!(!now.ready && now.wanted() && !now.spinning());
    let stale = now.stale.clone().expect("the old encoding stands in");
    assert_eq!(stale.key, first.key);
    assert!(stale.pixels);
    let (w, h) = (stale.rect.width, stale.rect.height);
    assert!(w < 24 && h <= 6, "{:?}", stale.rect);
    // The frame: the old picture's own cells, from its top-left corner
    // to where the rect ends, and none past it.
    for (row, col) in [(0, 0), (0, w - 1), (h - 1, 0), (h - 1, w - 1)] {
        let cell = placeholder::symbol(row, col, id).unwrap();
        assert!(screen.contains(&cell), "({row}, {col}): {screen}");
    }
    let past = placeholder::symbol(0, w, id).unwrap();
    assert!(!screen.contains(&past), "nothing right of the cut");
    // The terminal has the picture, in the box it was made for: nothing
    // is sent, so nothing can squeeze it into the smaller rect.
    out.clear();
    assert!(!layer
        .sync_virtual(screen_area, hits.images(), &store, &mut out)
        .unwrap());
    assert!(out.is_empty());
    // The window shrank too (the screen was cleared): the same bytes
    // again, after the delete, still 24 × 6 cells.
    let smaller = Rect::new(0, 0, 70, 24);
    assert!(layer
        .sync_virtual(smaller, hits.images(), &store, &mut out)
        .unwrap());
    let wire = String::from_utf8_lossy(&out).into_owned();
    assert!(wire.ends_with(&sent), "{wire:.160}");
    assert!(!wire.contains(",w="), "{wire:.160}");
    // The new size lands: its own picture and box.
    image::encode_all(&mut store, &hits);
    let (_, hits) = draw_in(&p, cx(&store, mode), small);
    assert!(hits.images()[0].ready && hits.images()[0].stale.is_none());
    out.clear();
    assert!(layer
        .sync_virtual(smaller, hits.images(), &store, &mut out)
        .unwrap());
    let wire = String::from_utf8_lossy(&out).into_owned();
    assert!(wire.contains(&format!("a=d,d=I,i={id}")), "old one deleted");
    assert!(wire.contains(&format!(",c={w},r=")), "{wire:.160}");
}
/// Renderer audit run 5, R5-4: a scroll key pressed before a text render
/// lands moves the text that lands (it used to be dropped).
#[test]
fn scrolling_before_the_text_lands_is_kept() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    p.scroll_by(1);
    answer(&mut p, Ok(ready(vec![], vec![])));
    assert_eq!(p.scroll(), 1);
    let mut p = pending_pane(&msg);
    assert!(scroll_action(&mut p, &Action::ScrollBottom));
    answer(&mut p, Ok(ready(vec![], vec![])));
    assert_eq!(p.scroll(), 2, "End: the last line");
}

/// R9 (non-blocking UI): a render runs on the engine task, never on the draw
/// path, so drawing a pane whose render is still pending does no render work —
/// it shows the spinner placeholder and returns at once, regardless of how
/// large the response body is. We time only the `term.draw` call (the frame
/// itself, with the keymap/theme context built once up front) over a huge
/// body and assert the median stays well under the 16 ms frame budget, and
/// that the pane is still pending after each draw (the draw never waited for
/// or produced a result).
#[test]
fn drawing_a_pending_render_never_blocks_the_frame() {
    // A large body would be slow to decode/render — but a pending draw only
    // paints the spinner, so its cost must not depend on the body size.
    let msg = response(&"<div>x</div>".repeat(50_000));
    let p = pending_pane(&msg);
    assert!(p.rendering(), "the render is pending");

    // Build the draw context once (keymap/theme construction is harness setup,
    // not the draw path we are measuring).
    let km = Keymap::defaults().unwrap();
    let theme = crate::theme::Theme::dark();
    let cx = RenderCx {
        theme: &theme,
        labels: crate::keymap::label::Labeler::new(&km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: Values {
            listener: "",
            config_dir: "",
            proxy_status: "",
            cert_url: "",
            ca_path: "",
            proxy_down: None,
        },
        images: image::ImageCx::default(),
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
        side_page: false,
        rail: false,
    };
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();

    let mut times: Vec<Duration> = Vec::with_capacity(64);
    for _ in 0..64 {
        let mut hits = HitMap::new();
        let start = Instant::now();
        term.draw(|f| {
            let rect = Rect::new(15, 2, 50, 14);
            let block = pane_block("Response · 200 · 1 KiB", true, &theme);
            let inner = block.inner(rect);
            f.render_widget(block, rect);
            chips_on_rule(&p, rect, f, &mut hits, &theme);
            if p.rendering() {
                let content = Rect {
                    x: inner.x + 1,
                    width: inner.width - 1,
                    ..inner
                };
                body(&p, content, &[Context::Editor], f, &mut hits, &cx, OWNER);
            }
        })
        .unwrap();
        times.push(start.elapsed());
        // The draw neither started nor awaited a render.
        assert!(p.rendering(), "still pending after a draw");
    }
    times.sort_unstable();
    let median = times[times.len() / 2];
    assert!(
        median < Duration::from_millis(16),
        "median draw of a pending render was {median:?}, over the 16 ms frame budget"
    );
}

/// Playtest A3 "everywhere": text taller than the pane gives the bar the
/// last column (the rows are laid out one cell short); the bar is in
/// lines and a drag shows line `to` at the top.
#[test]
fn a3_long_text_has_a_bar_and_a_drag_scrolls_by_line() {
    let msg = response("<p>x");
    let mut p = pending_pane(&msg);
    let lines: Vec<String> = (0..40)
        .map(|n| format!("line {n} of the decoded body"))
        .collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    answer(
        &mut p,
        Ok(Arc::new(Rendered {
            category: Category::Html,
            renderer: TEXT_ID,
            renderer_name: "Decoded body",
            output: RenderOutput::Text(text(&refs)),
            notes: Vec::new(),
            build_notes: Vec::new(),
            alternatives: Vec::new(),
            decoded_len: 64,
            width: None,
        })),
    );
    let (screen, hits) = draw(&p);
    let (track, bar) = hits
        .regions()
        .iter()
        .find_map(|(r, t)| match t {
            crate::hit::HitTarget::ScrollBar(b) => Some((*r, **b)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no bar:\n{screen}"));
    assert_eq!((bar.total, bar.offset), (40, 0));
    insta::assert_snapshot!("a3_render_text_bar", screen);
    let wheel = Action::Scroll {
        at: crate::action::MouseAt {
            column: track.x,
            row: track.y,
            target: Some(crate::hit::HitTarget::ScrollBar(Box::new(
                crate::hit::ScrollBar {
                    goto: Some(30),
                    ..bar
                },
            ))),
            mods: crate::keymap::Mods::default(),
        },
        dir: crate::action::ScrollDir::Down,
    };
    p.wheel(10, &wheel);
    assert_eq!((p.scroll(), p.scroll_row()), (30, 0));
    let (screen, _) = draw(&p);
    assert!(screen.contains("line 30 of"), "{screen}");
    // A short text keeps its whole width and draws no bar.
    let mut short = pending_pane(&msg);
    answer(&mut short, Ok(ready(vec![], vec![])));
    let (_, hits) = draw(&short);
    assert!(!hits
        .regions()
        .iter()
        .any(|(_, t)| matches!(t, crate::hit::HitTarget::ScrollBar(_))));
}
