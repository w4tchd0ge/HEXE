//! Parent-side tests for the PDF renderer (R7): the picture conversion,
//! availability gating and the timeout/cancel kill paths. The full
//! subprocess round trip and the zero-egress assertion live in the binary
//! crate's integration tests, where the real `hexe` worker exists
//! (`crates/hexe-tui/tests/pdf_worker.rs`).

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::render::tests::sample_pdf;
use super::*;
use crate::render::{GraphicsProtocol, RenderEnv};

fn sample_request() -> WorkerRequest {
    WorkerRequest {
        mode: proto::WorkerMode::Render,
        max_pages: 5,
        dpi: 110,
        max_total_pixels: u32::try_from(crate::render::image::MAX_PIXELS).unwrap(),
        max_side: crate::render::image::MAX_OUTPUT_SIDE,
        pdf: sample_pdf(),
    }
}

#[test]
fn composite_png_decodes_to_a_scrolling_pdf_picture() {
    let res = render::render_request(&sample_request()).expect("render");
    let page =
        to_pixels(&res.png, res.pages_rendered, res.pages_total, 5, true).expect("to_pixels");
    assert_eq!(page.format, "PDF");
    assert_eq!(page.width, res.width);
    assert_eq!(page.height, res.height);
    // A PDF is drawn like a page screenshot: scrolled, not fitted.
    let info = page.page.expect("page info for scrolling");
    assert_eq!(info.full_height, res.height);
    assert_eq!(info.blocked, 0);
    let pdf = info.pdf.expect("pdf info carried for the footer notices");
    assert_eq!(pdf.pages_rendered, res.pages_rendered);
    assert_eq!(pdf.pages_total, res.pages_total);
    assert_eq!(pdf.max_pages, 5);
    assert!(pdf.sandboxed);
}

#[test]
fn to_pixels_carries_the_reduced_isolation_flag() {
    let res = render::render_request(&sample_request()).expect("render");
    let page =
        to_pixels(&res.png, res.pages_rendered, res.pages_total, 5, false).expect("to_pixels");
    let pdf = page.page.and_then(|i| i.pdf).expect("pdf info");
    assert!(!pdf.sandboxed, "no namespace wrapper → not sandboxed");
}

#[test]
fn to_pixels_refuses_non_png_bytes() {
    let err = to_pixels(b"not a png at all", 1, 1, 5, true).unwrap_err();
    assert!(matches!(err, RenderError::Failed(_)));
}

#[test]
fn renderer_identity() {
    let r = PdfHayroRenderer::new();
    assert_eq!(r.id(), PDF_HAYRO_ID);
    assert_eq!(r.categories(), &[Category::Pdf]);
    assert!(r.needs_graphics());
}

#[test]
fn text_renderer_identity_and_needs_no_graphics() {
    let r = PdfTextRenderer::new();
    assert_eq!(r.id(), PDF_TEXT_ID);
    assert_eq!(r.categories(), &[Category::Pdf]);
    // The text view is the PDF fallback on a terminal without graphics.
    assert!(!r.needs_graphics());
    if cfg!(unix) {
        assert!(r.availability(&RenderEnv::default()).is_available());
    }
}

#[test]
fn text_view_carries_notes_and_escapes_control_bytes() {
    // Reduced isolation, a page cap and a NUL in the text all surface.
    let res = proto::TextResponse {
        text: "line one\nwith a \x00 and \x1b[31m escape".into(),
        pages_rendered: 2,
        pages_total: 5,
        truncated: false,
    };
    let view = text_to_view(&res, false, &CancellationToken::new());
    let joined: String = view
        .lines
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.text.clone()))
        .collect::<Vec<_>>()
        .join("|");
    assert!(joined.contains("no network sandbox"), "{joined}");
    assert!(joined.contains("pages 1–2 of 5"), "{joined}");
    // The escape byte and NUL are shown, never obeyed.
    assert!(joined.contains("\\x1b"), "{joined}");
    assert!(joined.contains("\\x00"), "{joined}");
    assert!(!joined.contains('\x1b'), "raw ESC leaked: {joined:?}");
}

#[test]
fn text_view_handles_empty_extraction() {
    let res = proto::TextResponse {
        text: "   \n  ".into(),
        pages_rendered: 1,
        pages_total: 1,
        truncated: false,
    };
    let view = text_to_view(&res, true, &CancellationToken::new());
    let joined: String = view
        .lines
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.text.clone()))
        .collect();
    assert!(joined.contains("no extractable text"), "{joined}");
}

#[test]
fn availability_does_not_need_a_pixel_protocol_cq13() {
    let r = PdfHayroRenderer::new();
    // CQ-13: half blocks show the pages, as they show an image.
    let none = RenderEnv::default();
    assert!(!none.has_pixels());
    let pixels = RenderEnv {
        graphics: GraphicsProtocol::Kitty,
        ..RenderEnv::default()
    };
    assert_eq!(r.availability(&none), r.availability(&pixels));
    if cfg!(unix) {
        assert!(r.availability(&none).is_available());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_worker_that_never_replies_times_out_and_is_killed() {
    // `/bin/sleep` reads no stdin and writes no stdout: the exchange never
    // completes, so the wall-clock timeout fires and the child is killed.
    let request = sample_request().encode();
    let r = run_worker(
        "/bin/sleep".into(),
        vec!["30".into()],
        request,
        Duration::from_millis(250),
        CancellationToken::new(),
    )
    .await;
    assert!(matches!(r, Err(RenderError::TimedOut(_))), "got {r:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_stops_the_worker() {
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        trigger.cancel();
    });
    let request = sample_request().encode();
    let r = run_worker(
        "/bin/sleep".into(),
        vec!["30".into()],
        request,
        Duration::from_secs(30),
        cancel,
    )
    .await;
    assert!(matches!(r, Err(RenderError::Cancelled)), "got {r:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_worker_that_floods_stdout_past_the_cap_does_not_hang_the_parent() {
    // A compromised/buggy worker that writes far more than the PNG cap and
    // never exits must not hang `run_worker`: the reader is bounded, and the
    // parent must stop waiting on the child and fail cleanly (QA-700).
    let request = sample_request().encode();
    let run = run_worker(
        // Writes zeros forever to stdout, ignoring stdin, never exiting.
        "/bin/sh".into(),
        vec!["-c".into(), "exec cat /dev/zero".into()],
        request,
        Duration::from_secs(30),
        CancellationToken::new(),
    );
    // The whole call must return well inside this outer bound.
    let r = tokio::time::timeout(Duration::from_secs(10), run).await;
    assert!(r.is_ok(), "run_worker hung on a flooding worker");
    assert!(matches!(r, Ok(Err(RenderError::Failed(_)))), "got {:?}", r);
}

#[cfg(unix)]
#[tokio::test]
async fn a_worker_that_is_missing_is_a_start_failure() {
    let r = run_worker(
        "/nonexistent/hexe-pdf-worker".into(),
        vec!["--render-worker".into(), "pdf".into()],
        sample_request().encode(),
        Duration::from_secs(2),
        CancellationToken::new(),
    )
    .await;
    assert!(
        matches!(r, Err(RenderError::Unavailable(Why::StartFailed { .. }))),
        "got {r:?}"
    );
}
