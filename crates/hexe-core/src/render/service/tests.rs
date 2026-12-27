//! RenderService pipeline tests: decode → classify → resolve → render →
//! cache, fallbacks, limits, invalidation, timeouts.

use std::io::Write as _;
use std::time::{Duration, Instant};

use super::*;
use crate::render::{Availability, Limits, RenderFuture, Renderer, StyledText, TextRenderer, Why};

fn response(head: &str, body: &[u8]) -> HttpMessage {
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\n{head}Content-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    HttpMessage::response(raw)
}

fn req(msg: HttpMessage) -> RenderRequest {
    RenderRequest {
        message: msg,
        choice: None,
        params: 0,
        url: None,
    }
}

fn lines(r: &Rendered) -> Vec<String> {
    match &r.output {
        RenderOutput::Text(t) => t
            .lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect())
            .collect(),
        RenderOutput::Pixels(_) => Vec::new(),
    }
}

/// An HTML renderer that answers with one line naming itself, or hangs.
#[derive(Debug)]
struct Fake {
    hang: bool,
}

impl Renderer for Fake {
    fn id(&self) -> &'static str {
        "html.text"
    }
    fn name(&self) -> &'static str {
        "HTML text"
    }
    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }
    fn needs_graphics(&self) -> bool {
        false
    }
    fn availability(&self, _: &RenderEnv) -> Availability {
        Availability::Available
    }
    fn render(&self, input: RenderInput, _: &Limits, cancel: CancellationToken) -> RenderFuture {
        let hang = self.hang;
        Box::pin(async move {
            if hang {
                cancel.cancelled().await;
                return Err(RenderError::Cancelled);
            }
            let mut l = crate::render::TextLine::default();
            l.push(
                &format!("fake {} bytes", input.body.len()),
                crate::render::TextStyle::Plain,
            );
            Ok(RenderOutput::Text(StyledText {
                lines: vec![l],
                cut: None,
                tabular: false,
            }))
        })
    }
}

fn with_fake(hang: bool) -> RenderService {
    RenderService::new(RenderRegistry::with(vec![
        Arc::new(Fake { hang }),
        Arc::new(TextRenderer),
    ]))
}

/// What the quick switch offers for HTML with the compiled renderers:
/// Chromium too where this host can run it (built in, browser and sandbox
/// found; half blocks do not rule it out, CQ-13). Asked of the renderer,
/// so the tests hold on a host without a browser.
fn html_alternatives() -> Vec<(&'static str, &'static str)> {
    let mut all = vec![
        ("html.text", "HTML text"),
        ("html.source", "HTML source"),
        ("body", "Decoded body"),
    ];
    let chromium =
        RenderRegistry::compiled().why_not("html.chromium", Category::Html, &RenderEnv::default());
    if chromium.is_none() {
        all.insert(0, ("html.chromium", "Chromium"));
    }
    all
}

#[tokio::test]
async fn html_round_trip_through_html_text() {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(b"<!doctype html><h1>hi</h1>").unwrap();
    let body = gz.finish().unwrap();
    let svc = RenderService::default();
    let msg = response(
        "Content-Type: text/html\r\nContent-Encoding: gzip\r\n",
        &body,
    );
    let r = svc
        .render(req(msg), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.category, Category::Html);
    assert_eq!(r.renderer, "html.text");
    assert_eq!(lines(&r), ["# hi"]);
    assert_eq!(r.alternatives, html_alternatives());
    assert!(r.notes.is_empty(), "{:?}", r.notes);
    assert!(r.build_notes.is_empty(), "{:?}", r.build_notes);
    // Laid out for the default width (the request said none).
    assert_eq!(r.width, Some(crate::render::DEFAULT_TEXT_WIDTH));
}

/// R4: the request's width reaches the layout (and keys the cache), and
/// the charset comes from the whole `Content-Type`, not the cut one shown.
#[tokio::test]
async fn html_text_follows_the_width_and_the_header_charset() {
    let svc = RenderService::default();
    let words = "word ".repeat(40);
    let body = format!("<!doctype html><p>{words}</p>");
    let msg = response("Content-Type: text/html\r\n", body.as_bytes());
    let mut q = req(msg.clone());
    q.params = 30;
    let narrow = svc.render(q, CancellationToken::new()).await.unwrap();
    assert_eq!(narrow.width, Some(30));
    assert!(lines(&narrow).iter().all(|l| l.chars().count() <= 30));
    let mut q = req(msg);
    q.params = 120;
    let wide = svc.render(q, CancellationToken::new()).await.unwrap();
    assert_eq!(wide.width, Some(120));
    assert!(lines(&wide).len() < lines(&narrow).len());
    // The decoded body does not reflow.
    let mut q = req(response("", b"<html>x"));
    q.choice = Some(TEXT_ID.into());
    q.params = 30;
    assert_eq!(
        svc.render(q, CancellationToken::new()).await.unwrap().width,
        None
    );

    let ct = format!(
        "Content-Type: text/html; {}charset=windows-1251\r\n",
        "x-padding=y; ".repeat(6)
    );
    let r = svc
        .render(
            req(response(&ct, b"<html><p>\xcf\xf0\xe8\xe2\xe5\xf2</p>")),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        lines(&r),
        ["Charset windows-1251 (from Content-Type)", "Привет"]
    );
}

/// UX R2 request 3: the build-gap note is for the renderable kinds only;
/// JSON or text is shown by its proper renderer, a quick switch is a
/// choice, and an available real renderer needs no note.
#[tokio::test]
async fn the_build_gap_note_is_only_for_renderable_kinds() {
    let svc = RenderService::default();
    #[cfg_attr(feature = "render-pdf-hayro", allow(unused_mut))]
    let mut cases: Vec<(&[u8], Option<&str>)> = vec![
        (&b"{\"a\":1}"[..], None),
        (b"plain text", None),
        // R3: images and SVG have real renderers now.
        (b"<svg xmlns='http://www.w3.org/2000/svg'/>", None),
        (b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", None),
    ];
    // Without a PDF renderer a PDF falls to the decoded body with a build-gap
    // note. With `render-pdf-hayro`, `pdf.text` renders it (R8: no graphics
    // protocol needed), so there is no note — and the row is dropped here so
    // the unit test does not spawn the real `hexe --render-worker pdf`.
    #[cfg(not(feature = "render-pdf-hayro"))]
    cases.push((b"%PDF-1.7\n", Some("PDF")));
    for (body, want) in cases {
        let r = svc
            .render(req(response("", body)), CancellationToken::new())
            .await
            .unwrap();
        let want: Vec<String> = want
            .map(|k| format!("{k} preview isn't in this build · showing the decoded body"))
            .into_iter()
            .collect();
        assert_eq!(r.build_notes, want, "{body:?}");
    }
    let mut q = req(response("", b"<html>"));
    q.choice = Some(TEXT_ID.into());
    let r = svc.render(q, CancellationToken::new()).await.unwrap();
    assert!(r.build_notes.is_empty(), "{:?}", r.build_notes);
    let r = with_fake(false)
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "html.text");
    assert!(r.build_notes.is_empty(), "{:?}", r.build_notes);
}

/// R3: images and SVG render as pixels; under `auto` a picture that does
/// not decode hands over to the next renderer with a note, while an
/// explicit pick fails with its reason.
#[tokio::test]
async fn pictures_render_and_failures_fall_back_under_auto() {
    let svc = RenderService::default();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='2'><rect width='4' height='2' fill='red'/></svg>";
    let r = svc
        .render(req(response("", svg)), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "svg");
    let RenderOutput::Pixels(p) = &r.output else {
        panic!("pixels")
    };
    assert_eq!((p.format, p.source), ("SVG", (4, 2)));
    assert_eq!(
        r.alternatives,
        [
            ("svg", "SVG"),
            ("svg.source", "SVG source"),
            (TEXT_ID, "Decoded body")
        ]
    );
    // An SVG over its caps: SVG source, with the reason.
    let bomb = format!(
        "<svg xmlns='http://www.w3.org/2000/svg'>{}</svg>",
        "<g/>".repeat(crate::render::svg::MAX_SVG_NODES)
    );
    let r = svc
        .render(req(response("", bomb.as_bytes())), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "svg.source");
    assert!(
        r.notes[0].starts_with("SVG failed: SVG has over")
            && r.notes[0].ends_with("· showing SVG source"),
        "{:?}",
        r.notes
    );
    // A cut PNG: the decoded body, with the reason.
    let r = svc
        .render(
            req(response("", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(r.renderer, TEXT_ID);
    assert!(r.notes[0].starts_with("Image failed: "), "{:?}", r.notes);
    // Picked explicitly: a failure, not a fallback.
    let mut q = req(response("", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"));
    q.choice = Some("image".into());
    let f = svc.render(q, CancellationToken::new()).await.unwrap_err();
    assert_eq!(f.category, Some(Category::RasterImage));
    assert!(f.message.starts_with("image is corrupt"), "{}", f.message);
}

#[tokio::test]
async fn content_type_mismatch_is_noted_not_obeyed() {
    let svc = RenderService::default();
    let msg = response("Content-Type: image/png\r\n", b"<html><body>gotcha");
    let r = svc
        .render(req(msg), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.category, Category::Html);
    assert_eq!(
        r.notes,
        ["Content-Type says image/png; the bytes look like HTML"]
    );
    // A hostile Content-Type cannot smuggle controls into the note.
    let msg = response("Content-Type: image/\x1b[31mpng\r\n", b"<html>");
    let r = svc
        .render(req(msg), CancellationToken::new())
        .await
        .unwrap();
    assert!(r.notes.iter().all(|n| !n.contains('\x1b')), "{:?}", r.notes);
}

#[tokio::test]
async fn hits_come_from_the_cache_until_settings_change() {
    let svc = RenderService::default();
    let msg = response("", b"plain");
    let a = svc
        .render(req(msg.clone()), CancellationToken::new())
        .await
        .unwrap();
    let b = svc
        .render(req(msg.clone()), CancellationToken::new())
        .await
        .unwrap();
    assert!(Arc::ptr_eq(&a, &b), "second render is a cache hit");
    assert_eq!(svc.cache_usage().0, 1);
    // A quick switch is another entry.
    let mut q = req(msg.clone());
    q.choice = Some(TEXT_ID.into());
    let c = svc.render(q, CancellationToken::new()).await.unwrap();
    assert!(!Arc::ptr_eq(&a, &c));
    assert_eq!(svc.cache_usage().0, 2);
    // Same settings: nothing changes.
    let g = svc.generation();
    assert!(!svc.configure(svc.settings(), svc.env()));
    assert_eq!((svc.generation(), svc.cache_usage().0), (g, 2));
    // New settings: the cache is emptied.
    let mut s = svc.settings();
    s.renderer.html = Choice::Off;
    assert!(svc.configure(s, svc.env()));
    assert_eq!(svc.cache_usage(), (0, 0));
    assert!(svc.generation() > g);
    let d = svc
        .render(req(msg), CancellationToken::new())
        .await
        .unwrap();
    assert!(!Arc::ptr_eq(&a, &d));
}

#[tokio::test]
async fn the_cache_respects_its_byte_budget() {
    let svc = RenderService::default();
    let mut s = svc.settings();
    s.cache_bytes = 64 * 1024;
    svc.configure(s, svc.env());
    for i in 0..40 {
        let body = format!("{i}\n").repeat(2000);
        let _ = svc
            .render(req(response("", body.as_bytes())), CancellationToken::new())
            .await
            .unwrap();
        assert!(svc.cache_usage().1 <= 64 * 1024, "{:?}", svc.cache_usage());
    }
    assert!(svc.cache_usage().0 < 40, "older entries were evicted");
}

#[tokio::test]
async fn off_fails_with_a_reason_and_keeps_alternatives() {
    let svc = RenderService::default();
    let mut s = svc.settings();
    s.renderer.html = Choice::Off;
    svc.configure(s, svc.env());
    let e = svc
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(e.category, Some(Category::Html));
    assert_eq!(
        e.message,
        "Rendering HTML is off · [render.renderer] html = \"off\""
    );
    assert_eq!(e.alternatives, html_alternatives());
    // The quick switch still renders it.
    let mut q = req(response("", b"<html>"));
    q.choice = Some(TEXT_ID.into());
    assert!(svc.render(q, CancellationToken::new()).await.is_ok());
}

/// Renderer audit run 3, S10 (what docs/CONFIG.md says): under `auto` a
/// terminal without a pixel protocol (and without `on_halfblocks`) gets
/// HTML text and no row about Chromium; only a pinned renderer says why
/// it is not drawing (the next test).
#[tokio::test]
async fn auto_without_terminal_graphics_shows_text_without_a_chromium_row() {
    let svc = RenderService::default();
    assert!(!svc.env().has_pixels());
    assert!(!svc.settings().chromium.on_halfblocks);
    let r = svc
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "html.text");
    let said = r
        .notes
        .iter()
        .chain(&r.build_notes)
        .any(|n| n.contains("Chromium") || n.contains("no terminal graphics"));
    assert!(!said, "{:?} {:?}", r.notes, r.build_notes);
}

#[tokio::test]
async fn unavailable_choice_falls_back_with_a_notice() {
    let svc = RenderService::default();
    let mut s = svc.settings();
    s.renderer.html = Choice::Renderer("html.chromium".into());
    svc.configure(s, svc.env());
    let r = svc
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "html.text");
    assert!(r.notes.is_empty(), "{:?}", r.notes);
    // With the feature, the default environment (half blocks, and the
    // engine's `on_halfblocks` off) is why (renderer audit D3).
    let why = if cfg!(all(feature = "render-chromium", target_os = "linux")) {
        "no terminal graphics"
    } else if cfg!(feature = "render-chromium") {
        return;
    } else {
        "not compiled in"
    };
    assert_eq!(
        r.build_notes,
        [format!("Chromium unavailable ({why}) · showing HTML text")]
    );
}

#[tokio::test]
async fn bodies_over_the_category_cap_fall_back_to_text() {
    let svc = with_fake(false);
    let r = svc
        .render(req(response("", b"<html>small")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "html.text");
    assert_eq!(lines(&r), ["fake 11 bytes"]);
    let mut s = svc.settings();
    s.limits.max_body_html = 8;
    svc.configure(s, svc.env());
    let r = svc
        .render(req(response("", b"<html>small")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, TEXT_ID);
    assert_eq!(
        r.notes,
        ["Body is over the 8 B HTML render limit · showing Decoded body"]
    );
}

#[tokio::test]
async fn hung_renderers_time_out_and_cancel_stops_early() {
    let svc = with_fake(true);
    let mut s = svc.settings();
    // Clamped up to the 1 s minimum.
    s.limits.timeout = Duration::ZERO;
    svc.configure(s, svc.env());
    assert_eq!(svc.settings().limits.timeout, Duration::from_secs(1));
    let started = Instant::now();
    // Pinned, so the timeout is the result (named); under `auto` it would
    // hand over to the body renderer (R5 QA-542, tested below).
    let mut q = req(response("", b"<html>"));
    q.choice = Some("html.text".into());
    let e = svc.render(q, CancellationToken::new()).await.unwrap_err();
    assert_eq!(e.message, "render timed out after 1 s");
    assert_eq!(e.renderer, Some("HTML text"));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(svc.cache_usage().0, 0, "failures are not cached");

    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        c2.cancel();
    });
    let e = svc
        .render(req(response("", b"<p>x")), cancel)
        .await
        .unwrap_err();
    assert_eq!(e.message, "render cancelled");
}

#[tokio::test]
async fn settings_are_clamped_to_hard_maxima() {
    let svc = RenderService::default();
    let mut s = svc.settings();
    s.limits.max_body_pdf = u64::MAX;
    s.limits.pdf_max_pages = 10_000;
    s.limits.pdf_dpi = 9_999;
    s.limits.max_images = u32::MAX;
    s.limits.timeout = Duration::from_secs(3600);
    s.cache_bytes = u64::MAX;
    svc.configure(s, svc.env());
    let got = svc.settings();
    assert_eq!(got.limits.max_body_pdf, crate::render::HARD_MAX_BODY_PDF);
    assert_eq!(got.limits.pdf_max_pages, crate::render::HARD_MAX_PDF_PAGES);
    assert_eq!(got.limits.pdf_dpi, crate::render::HARD_MAX_PDF_DPI);
    assert_eq!(got.limits.max_images, crate::render::HARD_MAX_IMAGES);
    assert_eq!(got.limits.timeout, crate::render::HARD_MAX_TIMEOUT);
    assert_eq!(got.cache_bytes, crate::render::HARD_MAX_CACHE);
}

#[tokio::test]
async fn decode_problems_are_noted() {
    let svc = RenderService::default();
    let r = svc
        .render(
            req(response("Content-Encoding: compress\r\n", b"\x1f\x9d\x90")),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        r.notes,
        ["Content-Encoding compress is not supported · body still encoded"]
    );
    // Unrenderable bytes still show (as hex).
    assert_eq!(r.category, Category::Other);
    assert!(lines(&r)[0].starts_with("00000000  1f 9d 90"));
}

#[test]
fn why_reads_well() {
    assert_eq!(Why::NoGraphicsProtocol.to_string(), "no terminal graphics");
    assert_eq!(
        Why::SandboxUnavailable {
            detail: "no user namespaces".into()
        }
        .to_string(),
        "sandbox could not start: no user namespaces"
    );
    assert_eq!(mib(5 * 1024 * 1024), "5 MiB");
    assert_eq!(mib(1536 * 1024), "1.5 MiB");
    assert_eq!(clip("a\u{202e}b", 10), "a·b");
    assert_eq!(clip("abcdef", 3), "abc…");
}

// ---- QA R2 -----------------------------------------------------------------

/// An HTML renderer that waits for `go` before answering.
#[derive(Debug)]
struct Gated {
    started: Arc<tokio::sync::Notify>,
    go: Arc<tokio::sync::Notify>,
}

impl Renderer for Gated {
    fn id(&self) -> &'static str {
        "html.text"
    }
    fn name(&self) -> &'static str {
        "HTML text"
    }
    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }
    fn needs_graphics(&self) -> bool {
        false
    }
    fn availability(&self, _: &RenderEnv) -> Availability {
        Availability::Available
    }
    fn render(&self, _: RenderInput, _: &Limits, _: CancellationToken) -> RenderFuture {
        let (started, go) = (Arc::clone(&self.started), Arc::clone(&self.go));
        Box::pin(async move {
            started.notify_one();
            go.notified().await;
            Ok(RenderOutput::Text(StyledText::default()))
        })
    }
}

/// A render that began under old settings and finishes after a reload
/// answers its caller but is not cached (it may have resolved to a
/// renderer the new settings turn off).
#[tokio::test]
async fn a_stale_render_finishing_after_a_reload_is_not_cached() {
    let started = Arc::new(tokio::sync::Notify::new());
    let go = Arc::new(tokio::sync::Notify::new());
    let svc = Arc::new(RenderService::new(RenderRegistry::with(vec![
        Arc::new(Gated {
            started: Arc::clone(&started),
            go: Arc::clone(&go),
        }),
        Arc::new(TextRenderer),
    ])));
    let s2 = Arc::clone(&svc);
    let job = tokio::spawn(async move {
        s2.render(req(response("", b"<html>x")), CancellationToken::new())
            .await
    });
    started.notified().await;
    let mut s = svc.settings();
    s.renderer.html = Choice::Off;
    assert!(svc.configure(s, svc.env()));
    go.notify_one();
    let r = job.await.unwrap().unwrap();
    assert_eq!(r.renderer, "html.text");
    assert_eq!(svc.cache_usage(), (0, 0), "stale result cached");
    // Under the new settings the same response is off.
    let e = svc
        .render(req(response("", b"<html>x")), CancellationToken::new())
        .await
        .unwrap_err();
    assert!(e.message.contains("is off"), "{}", e.message);
}

/// A 64 MiB gzip bomb goes through R1's budget: decoding stops at the
/// largest category cap, the text view shows its first 256 KiB, the cut
/// is noted and the cached result is small.
#[tokio::test]
async fn a_64_mib_bomb_is_cut_at_the_decode_budget() {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let chunk = vec![b'A'; 1024 * 1024];
    for _ in 0..64 {
        gz.write_all(&chunk).unwrap();
    }
    let body = gz.finish().unwrap();
    assert!(body.len() < 1024 * 1024);
    let svc = RenderService::default();
    let budget = svc.settings().limits.decode_budget();
    let started = Instant::now();
    let r = svc
        .render(
            req(response("Content-Encoding: gzip\r\n", &body)),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(u64::try_from(r.decoded_len).unwrap(), budget, "cut there");
    assert!(
        r.notes
            .iter()
            .any(|n| n.starts_with("Decoded body is over")),
        "{:?}",
        r.notes
    );
    let RenderOutput::Text(t) = &r.output else {
        panic!("text");
    };
    assert_eq!(t.lines.len(), 2, "one cut line and the size note");
    assert!(r.output.cost() < 64 * 1024, "{}", r.output.cost());
}

/// A request cancelled before it starts never decodes or renders.
#[tokio::test]
async fn a_cancelled_request_does_no_work() {
    let svc = with_fake(true);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let started = Instant::now();
    let e = svc
        .render(req(response("", b"<html>")), cancel)
        .await
        .unwrap_err();
    assert_eq!(e.message, "render cancelled");
    // "Did not hang": the message above is what says it never started.
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(svc.cache_usage().0, 0);
}

// ---- R5 --------------------------------------------------------------------

/// A pixel HTML renderer that turns out unavailable when it runs (its
/// sandbox did not start), and records what it was configured with.
#[derive(Debug, Default)]
struct NoSandbox {
    configured: std::sync::Mutex<Vec<RenderEnv>>,
}

impl Renderer for NoSandbox {
    fn id(&self) -> &'static str {
        "html.chromium"
    }
    fn name(&self) -> &'static str {
        "Chromium"
    }
    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }
    fn needs_graphics(&self) -> bool {
        true
    }
    fn availability(&self, _: &RenderEnv) -> Availability {
        Availability::Available
    }
    fn configure(&self, _: &RenderSettings, env: &RenderEnv) {
        self.configured.lock().unwrap().push(*env);
    }
    fn render(&self, _: RenderInput, _: &Limits, _: CancellationToken) -> RenderFuture {
        Box::pin(async {
            Err(RenderError::Unavailable(Why::SandboxUnavailable {
                detail: "No usable sandbox!".into(),
            }))
        })
    }
}

/// A renderer found unavailable at run time hands over to the next one,
/// chosen or not, with the reason as a build note.
#[tokio::test]
async fn a_renderer_unavailable_at_run_time_falls_back() {
    let fake = Arc::new(NoSandbox::default());
    let svc = RenderService::new(RenderRegistry::with(vec![
        Arc::clone(&fake) as Arc<dyn Renderer>,
        Arc::new(TextRenderer),
    ]));
    let env = RenderEnv {
        graphics: crate::render::GraphicsProtocol::Kitty,
        cell_px: (9, 18),
    };
    svc.configure(svc.settings(), env);
    // Configured at creation and on every change.
    assert_eq!(
        *fake.configured.lock().unwrap(),
        [RenderEnv::default(), env]
    );
    for choice in [None, Some("html.chromium".to_owned())] {
        let mut q = req(response("", b"<html>"));
        q.choice = choice.clone();
        let r = svc.render(q, CancellationToken::new()).await.unwrap();
        assert_eq!(r.renderer, TEXT_ID, "{choice:?}");
        // A sandbox fault is a visible warning, not a muted build note
        // (R5 QA-541).
        assert_eq!(
            r.notes,
            ["Chromium unavailable (sandbox could not start: No usable sandbox!) · showing Decoded body"],
            "{choice:?}"
        );
        assert!(r.build_notes.is_empty(), "{:?}", r.build_notes);
    }
    // Nothing else to fall back to: the reason is the failure, named.
    let alone = RenderService::new(RenderRegistry::with(vec![Arc::new(NoSandbox::default())]));
    alone.configure(alone.settings(), env);
    let f = alone
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(
        f.message,
        "renderer unavailable: sandbox could not start: No usable sandbox!"
    );
    assert_eq!(f.renderer, Some("Chromium"));
}

/// A renderer unavailable up front (its binary is missing), higher
/// priority than the body renderer.
#[derive(Debug)]
struct Missing;

impl Renderer for Missing {
    fn id(&self) -> &'static str {
        "html.chromium"
    }
    fn name(&self) -> &'static str {
        "Chromium"
    }
    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }
    fn needs_graphics(&self) -> bool {
        true
    }
    fn availability(&self, _: &RenderEnv) -> Availability {
        Availability::Unavailable(Why::BinaryMissing {
            name: "chromium".into(),
        })
    }
    fn render(&self, _: RenderInput, _: &Limits, _: CancellationToken) -> RenderFuture {
        Box::pin(async { Err(RenderError::Unavailable(Why::Unknown)) })
    }
}

/// R5 QA-541: under `auto`, a Chromium whose binary is missing is named
/// in a visible warning row even though the body renderer draws fine.
#[tokio::test]
async fn auto_names_an_up_front_fault_it_skipped() {
    // Missing (unavailable) → the HTML text renderer draws; the body
    // renderer is only a last resort (its presence would add the "not in
    // this build" note, which a real registry with html.text avoids).
    let svc = RenderService::new(RenderRegistry::with(vec![
        Arc::new(Missing),
        Arc::new(Fake { hang: false }),
        Arc::new(TextRenderer),
    ]));
    // CQ-13: with half blocks `auto` would not have taken a pixel renderer
    // anyway, so its fault is not this render's news.
    let r = svc
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "html.text");
    assert!(r.notes.is_empty(), "{:?}", r.notes);
    let pixels = RenderEnv {
        graphics: crate::render::GraphicsProtocol::Kitty,
        ..svc.env()
    };
    svc.configure(svc.settings(), pixels);
    let r = svc
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, "html.text");
    assert_eq!(
        r.notes,
        ["Chromium unavailable (chromium not found) · showing HTML text"]
    );
    assert!(r.build_notes.is_empty(), "{:?}", r.build_notes);
}

/// R5 QA-542: under `auto`, a renderer that times out hands over to the
/// next one with a visible warning row naming it; a pinned one keeps the
/// timeout (named, tested in `hung_renderers_time_out_and_cancel_stops_early`).
#[tokio::test]
async fn auto_timeout_falls_back_and_names_the_renderer() {
    let svc = with_fake(true);
    let mut s = svc.settings();
    s.limits.timeout = Duration::ZERO; // clamped to the 1 s minimum
    svc.configure(s, svc.env());
    let r = svc
        .render(req(response("", b"<html>")), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.renderer, TEXT_ID);
    assert_eq!(
        r.notes,
        ["HTML text: render timed out after 1 s · showing Decoded body"]
    );
}

/// An HTML renderer that answers with the document URL it was given.
#[derive(Debug)]
struct SaysUrl;

impl Renderer for SaysUrl {
    fn id(&self) -> &'static str {
        "html.text"
    }
    fn name(&self) -> &'static str {
        "HTML text"
    }
    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }
    fn needs_graphics(&self) -> bool {
        false
    }
    fn availability(&self, _: &RenderEnv) -> Availability {
        Availability::Available
    }
    fn render(&self, input: RenderInput, _: &Limits, _: CancellationToken) -> RenderFuture {
        Box::pin(async move {
            let mut l = crate::render::TextLine::default();
            l.push(
                input.url.as_deref().unwrap_or("no url"),
                crate::render::TextStyle::Plain,
            );
            Ok(RenderOutput::Text(StyledText {
                lines: vec![l],
                cut: None,
                tabular: false,
            }))
        })
    }
}

/// Renderer audit D1: the request's URL reaches the renderer (cleaned: no
/// fragment, `http(s)` only) and is part of the cache key, since the same
/// bytes at another URL load other images.
#[tokio::test]
async fn the_document_url_reaches_the_renderer_and_keys_the_cache() {
    let svc = RenderService::new(RenderRegistry::with(vec![
        Arc::new(SaysUrl),
        Arc::new(TextRenderer),
    ]));
    let at = |url: Option<&str>| RenderRequest {
        url: url.map(str::to_owned),
        ..req(response("Content-Type: text/html\r\n", b"<html>"))
    };
    for (url, want) in [
        (
            Some("http://shop.example/a/page.html#top"),
            "http://shop.example/a/page.html",
        ),
        (Some("https://shop.example/b/"), "https://shop.example/b/"),
        (None, "no url"),
        (Some("file:///etc/passwd"), "no url"),
        (Some("http://user:pw@shop.example/"), "no url"),
    ] {
        let r = svc.render(at(url), CancellationToken::new()).await.unwrap();
        assert_eq!(lines(&r), [want], "{url:?}");
    }
    let (a, b) = (
        svc.render(at(Some("http://shop.example/a")), CancellationToken::new())
            .await
            .unwrap(),
        svc.render(at(Some("http://shop.example/a")), CancellationToken::new())
            .await
            .unwrap(),
    );
    assert!(Arc::ptr_eq(&a, &b), "the same URL is a cache hit");
}
