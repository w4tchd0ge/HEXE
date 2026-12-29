//! R4: HTML text and HTML source in the Render view. Snapshots at 80×24
//! and 200×60 (the pane fills the screen, as a zoomed Response pane), the
//! hostile fixture drawn through the real pipeline (no cell holds a
//! character a terminal would act on), theme styles for links and markup,
//! and the reflow after a resize.

use hexe_core::render::html::{html_source, html_text};
use hexe_core::render::CancellationToken;
use ratatui::style::Modifier;

use super::*;

/// A small but realistic page: navigation, headings, a table, a form,
/// a list, code and links.
const PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Acme · Sign in</title>
<link rel="stylesheet" href="/static/site.css"><script src="/static/app.js"></script>
</head><body>
<nav><a href="/">Home</a> | <a href="/docs">Docs</a> | <a href="/login">Sign in</a></nav>
<h1>Sign in to Acme</h1>
<p>Use your <strong>work account</strong>. Accounts are locked after <em>five</em>
failed attempts; see the <a href="https://acme.test/help/lockout">lockout policy</a>.</p>
<form action="/session" method="post">
<label>Email <input name="email" type="email"></label>
<label>Password <input name="password" type="password"></label>
<input type="hidden" name="csrf" value="7f3a9c">
<button>Sign in</button>
</form>
<h2>Status</h2>
<table><tr><th>Service</th><th>State</th><th>Since</th></tr>
<tr><td>API</td><td>up</td><td>09:12</td></tr>
<tr><td>Search</td><td>degraded</td><td>11:40</td></tr></table>
<h2>Changelog</h2>
<ul><li>2.4.1: fixed <code>redirect_uri</code> check</li><li>2.4.0: SSO via SAML</li></ul>
<pre>GET /api/v2/me HTTP/1.1
Authorization: Bearer …</pre>
<footer>© 2026 Acme · <a href="mailto:security@acme.test">security@acme.test</a></footer>
</body></html>"#;

fn rendered(
    output: StyledText,
    renderer: &'static str,
    name: &'static str,
    width: Option<u16>,
) -> Arc<Rendered> {
    Arc::new(Rendered {
        category: Category::Html,
        renderer,
        renderer_name: name,
        output: RenderOutput::Text(output),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![
            ("html.text", "HTML text"),
            ("html.source", "HTML source"),
            (TEXT_ID, "Decoded body"),
        ],
        decoded_len: PAGE.len(),
        width,
    })
}

/// The pane's text width for a `w`-cell screen in [`draw_full`].
fn text_cols(w: u16) -> u16 {
    // Pane border (2) and the one-cell left gutter.
    w - 3
}

fn html_pane(body: &[u8], width: u16, source: bool) -> RenderPane {
    let c = CancellationToken::new();
    let r = if source {
        rendered(
            html_source(body, None, &c).expect("source"),
            "html.source",
            "HTML source",
            None,
        )
    } else {
        rendered(
            html_text(body, None, width, &c).expect("text"),
            "html.text",
            "HTML text",
            Some(width),
        )
    };
    let mut p = RenderPane::default();
    let msg = HttpMessage::response(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes()
        .into_iter()
        .chain(body.iter().copied())
        .collect::<Vec<u8>>(),
    );
    p.show_for_test(&msg, State::Ready(r));
    p
}

/// Draws `p` as a full-screen Response pane on a `w`×`h` screen; the
/// screen as text and the buffer.
fn draw_full(p: &RenderPane, w: u16, h: u16) -> (String, ratatui::buffer::Buffer) {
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
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    let mut hits = HitMap::new();
    term.draw(|f| {
        let rect = Rect::new(0, 0, w, h);
        let block = pane_block("Response · 200 · 2 KiB", true, &theme);
        let inner = block.inner(rect);
        f.render_widget(block, rect);
        chips_on_rule(p, rect, f, &mut hits, &theme);
        let content = Rect {
            x: inner.x + 1,
            width: inner.width - 1,
            ..inner
        };
        body(p, content, &[Context::Editor], f, &mut hits, &cx, OWNER);
    })
    .unwrap();
    let buf = term.backend().buffer().clone();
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
    (out, buf)
}

#[test]
fn snapshot_html_text_80x24() {
    let p = html_pane(PAGE.as_bytes(), text_cols(80), false);
    let (screen, _) = draw_full(&p, 80, 24);
    insta::assert_snapshot!("render_html_text_80x24", screen);
}

#[test]
fn snapshot_html_text_200x60() {
    let p = html_pane(PAGE.as_bytes(), text_cols(200), false);
    let (screen, _) = draw_full(&p, 200, 60);
    insta::assert_snapshot!("render_html_text_200x60", screen);
}

#[test]
fn snapshot_html_source_80x24() {
    let p = html_pane(PAGE.as_bytes(), text_cols(80), true);
    let (screen, _) = draw_full(&p, 80, 24);
    insta::assert_snapshot!("render_html_source_80x24", screen);
}

#[test]
fn snapshot_html_source_200x60() {
    let p = html_pane(PAGE.as_bytes(), text_cols(200), true);
    let (screen, _) = draw_full(&p, 200, 60);
    insta::assert_snapshot!("render_html_source_200x60", screen);
}

/// Links are underlined accent text; markup uses the editor's colours.
#[test]
fn links_and_markup_use_theme_styles() {
    let theme = crate::theme::Theme::dark();
    let p = html_pane(PAGE.as_bytes(), text_cols(80), false);
    let (screen, buf) = draw_full(&p, 80, 24);
    let row = screen
        .lines()
        .position(|l| l.contains("Home[1]"))
        .expect("nav row");
    let col = screen
        .lines()
        .nth(row)
        .and_then(|l| l.find("Home"))
        .expect("col");
    let cell = &buf[(u16::try_from(col).unwrap(), u16::try_from(row).unwrap())];
    assert_eq!(cell.fg, theme.accent);
    assert!(cell.modifier.contains(Modifier::UNDERLINED));

    let p = html_pane(PAGE.as_bytes(), text_cols(80), true);
    let (screen, buf) = draw_full(&p, 80, 24);
    let row = screen
        .lines()
        .position(|l| l.contains("<html"))
        .expect("row");
    let col = screen
        .lines()
        .nth(row)
        .and_then(|l| l.find("html"))
        .expect("col");
    let cell = &buf[(u16::try_from(col).unwrap(), u16::try_from(row).unwrap())];
    let tag = theme.syntax.get(crate::theme::Syn::MarkupTagName);
    assert_eq!(Some(cell.fg), tag.fg);
}

/// The hostile fixture (core `render/html/hostile.html`, every way a page
/// reaches the network plus terminal escapes, raw and as references),
/// drawn: no cell holds a control, bidi or zero-width character, and the
/// escapes are visible.
#[test]
fn hostile_fixture_draws_only_safe_cells() {
    let mut page = include_str!("../../../../hexe-core/src/render/html/hostile.html")
        .replace("SINK", "sink.test")
        .into_bytes();
    page.extend_from_slice(b"<p>raw \x1b[2J\x1b]52;c;eA==\x07 \xc2\x9b31m end</p>");
    for source in [false, true] {
        for (w, h) in [(80u16, 24u16), (200, 60)] {
            let mut p = html_pane(&page, text_cols(w), source);
            let mut all = String::new();
            // Scroll through the whole output.
            for _ in 0..40 {
                let (screen, buf) = draw_full(&p, w, h);
                for cell in buf.content() {
                    assert!(
                        !cell
                            .symbol()
                            .chars()
                            .any(hexe_core::http::display::is_hidden_char),
                        "unsafe cell {:?} (source {source}, {w}x{h})",
                        cell.symbol()
                    );
                }
                all.push_str(&screen);
                p.scroll_by(i32::from(h) - 4);
            }
            assert!(all.contains("\\u{1b}") || all.contains("\\x1b"), "{all}");
            // The source shows `&#x202e;` as written; the text decodes it.
            assert!(source || all.contains("u{202e}"), "{all}");
        }
    }
    let p = html_pane(&page, text_cols(80), false);
    let (screen, _) = draw_full(&p, 80, 24);
    insta::assert_snapshot!("render_html_hostile_80x24", screen);
}

/// A resize lays HTML text out again after a pause, keeping the old
/// layout on screen; the first answer for an unknown width reflows at
/// once; the decoded body never asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn html_text_reflows_after_a_resize() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut cx = ToolCx::new(Some(handle.clone()));
    let mut p = RenderPane::default();
    let words = "lorem ipsum dolor sit amet ".repeat(20);
    p.set_subject(
        Some(&response(&format!("<!doctype html><p>{words}</p>"))),
        &mut cx,
    );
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
    assert_eq!(r.renderer, "html.text");
    assert_eq!(r.width, Some(hexe_core::render::DEFAULT_TEXT_WIDTH));
    // Never drawn: nothing to refit.
    assert_eq!(p.deadline(), None);

    // Drawn 40 wide: the width was unknown when asked, so at once.
    p.set_cols(40);
    let now = Instant::now();
    let due = p.deadline().expect("refit due");
    assert!(due <= now);
    assert!(p.on_tick(now, &mut cx));
    let refresh = p.refresh.expect("refresh asked");
    assert!(matches!(p.state(), State::Ready(_)), "old layout kept");
    assert_eq!(p.deadline(), None, "nothing while the refresh is out");
    let n = rig
        .wait_for(
            "reflowed",
            |n| matches!(n, EngineNotice::Rendered { request: r, .. } if *r == refresh),
        )
        .await;
    assert!(p.on_engine(&n));
    let State::Ready(r) = p.state() else {
        panic!("ready");
    };
    assert_eq!(r.width, Some(40));
    assert_eq!(p.deadline(), None, "fits");

    // Resized to 60: waits REFIT_AFTER for the width to settle.
    p.set_cols(60);
    let t0 = Instant::now();
    assert!(!p.on_tick(t0, &mut cx));
    assert_eq!(p.deadline(), Some(t0 + REFIT_AFTER));
    assert!(!p.on_tick(t0 + REFIT_AFTER / 2, &mut cx));
    // Moved again before settling: the wait starts over.
    p.set_cols(70);
    let t1 = t0 + REFIT_AFTER;
    assert!(!p.on_tick(t1, &mut cx));
    assert_eq!(p.deadline(), Some(t1 + REFIT_AFTER));
    assert!(p.on_tick(t1 + REFIT_AFTER, &mut cx));
    assert!(p.refresh.is_some(), "refresh asked");
    // A new response cancels the refresh and starts over.
    p.set_subject(Some(&response("<p>other")), &mut cx);
    assert!(p.refresh.is_none());
    assert!(matches!(p.state(), State::Pending { .. }));

    // The decoded body does not reflow.
    p.cancel(&cx);
    p.state = State::Idle;
    p.quick = Some(TEXT_ID.into());
    p.ensure(&mut cx);
    let State::Pending { request, .. } = p.state else {
        panic!("pending");
    };
    let n = rig
        .wait_for(
            "body",
            |n| matches!(n, EngineNotice::Rendered { request: r, .. } if *r == request),
        )
        .await;
    assert!(p.on_engine(&n));
    p.set_cols(30);
    assert_eq!(p.deadline(), None);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A refresh that fails keeps the old layout and is not asked again for
/// that width.
#[test]
fn a_failed_refresh_keeps_the_layout() {
    let mut p = html_pane(b"<p>x</p>", 100, false);
    p.ready_at = Some(Instant::now());
    p.set_cols(50);
    p.refresh = Some(9);
    p.asked_width = 50;
    assert!(p.on_engine(&EngineNotice::Rendered {
        request: 9,
        result: Err(RenderFailure {
            category: Some(Category::Html),
            message: "render timed out after 10 s".into(),
            alternatives: Vec::new(),
            renderer: Some("HTML text"),
        }),
    }));
    assert!(matches!(p.state(), State::Ready(_)));
    assert_eq!(p.deadline(), None, "not asked again at 50");
    p.set_cols(51);
    assert!(p.deadline().is_some(), "another width may be tried");
}

/// R4 UX review: the link at the caret gets "Go to link [n] target" and
/// "Copy link [n] target" in the menu; going scrolls to the link list,
/// copying copies the target as shown. Nothing is followed.
#[test]
fn links_at_the_caret_can_be_reached_and_copied() {
    let mut p = html_pane(PAGE.as_bytes(), text_cols(80), false);
    let (screen, _) = draw_full(&p, 80, 24);
    let row = screen
        .lines()
        .position(|l| l.contains("Docs[2]"))
        .expect("nav row");
    let col = screen
        .lines()
        .nth(row)
        .and_then(|l| l.chars().position(|c| c == 'D'))
        .expect("col");
    let click = Action::Click(crate::action::MouseAt {
        column: u16::try_from(col).unwrap(),
        row: u16::try_from(row).unwrap(),
        target: None,
        mods: crate::keymap::Mods::NONE,
    });
    p.pointer(&click, Instant::now());
    assert_eq!(p.link_at_caret(), Some(2));
    let labels: Vec<String> = menu_entries(&p, Vec::new())
        .iter()
        .map(|e| e.label().to_owned())
        .collect();
    assert!(
        labels.iter().any(|l| l == "Go to link [2] target"),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|l| l == "Copy link [2] target"),
        "{labels:?}"
    );

    let mut cx = ToolCx::default();
    assert!(p.run(RenderCmd::CopyLink(2), &mut cx));
    let copied = cx.take_requests().into_iter().find_map(|r| match r {
        AppRequest::CopyShown { text } => Some(text),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("/docs"));
    assert!(p.run(RenderCmd::GoToLink(2), &mut cx));
    let (screen, _) = draw_full(&p, 80, 24);
    assert_eq!(
        screen
            .lines()
            .nth(2)
            .map(|l| l.trim_end_matches(['┃', '│', '█', ' '])),
        Some(" [2]: /docs")
    );
    // An unknown link says so.
    assert!(p.run(RenderCmd::GoToLink(99), &mut cx));
    assert!(cx
        .take_requests()
        .iter()
        .any(|r| matches!(r, AppRequest::Toast(t, _) if t == "No link [99] on this page")));
    // The source view has no links.
    let p = html_pane(PAGE.as_bytes(), text_cols(80), true);
    assert_eq!(p.link_at_caret(), None);
}

/// R4 UX review: Cycle renderer has a non-Alt default (F6) next to
/// Alt+N, and the header names where it goes next.
#[test]
fn cycle_renderer_is_discoverable() {
    use crate::keymap::chord::Key;
    use crate::keymap::{KeyChord, Mods};
    let km = Keymap::defaults().unwrap();
    for chord in [
        KeyChord::new(Mods::NONE, Key::F(6)),
        KeyChord::new(
            Mods {
                alt: true,
                ..Mods::NONE
            },
            Key::Char('n'),
        ),
    ] {
        assert_eq!(
            km.lookup(&[Context::Editor], &chord),
            Some(&Action::Render(RenderCmd::Cycle)),
            "{chord:?}"
        );
    }
    assert_eq!(RenderCmd::Cycle.meta().1, "Cycle renderer (this response)");
    let p = html_pane(PAGE.as_bytes(), text_cols(80), false);
    let (screen, _) = draw_full(&p, 80, 24);
    // R5 MUST#1: both cycle keys shown (a non-Alt alternate).
    assert!(
        screen.contains("HTML text ▸ · Alt+N / F6 source"),
        "{screen}"
    );
    assert_eq!(super::super::short_name("Decoded body"), "decoded body");
    assert_eq!(super::super::short_name("SVG source"), "source");
}

/// R4 UX review: cut output says so in the header row.
#[test]
fn truncated_output_is_flagged_in_the_header() {
    let big = "<p>x</p>\n".repeat(hexe_core::render::TEXT_MAX_BYTES / 8);
    let p = html_pane(big.as_bytes(), text_cols(120), true);
    let (screen, _) = draw_full(&p, 120, 24);
    let header = screen.lines().nth(1).unwrap_or_default();
    assert!(
        header.contains("· truncated · 256 KiB of 288 KiB"),
        "{header}"
    );
}
