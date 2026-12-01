//! R7 UX review: a PDF render shows its page count when the document has
//! more pages than were drawn, warns when it ran without a network
//! namespace (QA-701), and names a worker spawn failure.

use super::*;
use hexe_core::render::{PageInfo, PdfInfo, PixelPage};

/// A `w × h` grey PDF composite carrying `pdf` metadata.
fn pdf_page(w: u32, h: u32, pdf: PdfInfo) -> PixelPage {
    PixelPage {
        id: 91,
        width: w,
        height: h,
        rgba: vec![0xf0; (w * h * 4) as usize],
        format: "PDF",
        source: (w, h),
        text_not_drawn: false,
        page: Some(PageInfo {
            full_height: h,
            pdf: Some(pdf),
            ..PageInfo::default()
        }),
    }
}

fn pdf_render(p: PixelPage) -> Arc<Rendered> {
    Arc::new(Rendered {
        category: Category::Pdf,
        renderer: "pdf.hayro",
        renderer_name: "PDF (hayro)",
        output: RenderOutput::Pixels(p),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![("pdf.hayro", "PDF (hayro)"), (TEXT_ID, "Decoded body")],
        decoded_len: 2048,
        width: None,
    })
}

fn draw_picture(r: Arc<Rendered>) -> String {
    let p = picture_pane(r);
    draw_with(
        &p,
        image::ImageCx {
            store: Some(&image::ImageStore::default()),
            ..Default::default()
        },
    )
    .0
}

/// More pages than drawn, and no namespace: both notices show, and the
/// footer carries no "requests blocked" counter (a PDF makes none).
#[test]
fn a_capped_unsandboxed_pdf_says_both() {
    let info = PdfInfo {
        pages_rendered: 3,
        pages_total: 12,
        max_pages: 5,
        sandboxed: false,
    };
    let screen = draw_picture(pdf_render(pdf_page(470, 600, info)));
    assert!(
        screen.contains("⚠ no network sandbox (bwrap/unshare not found)"),
        "{screen}"
    );
    assert!(
        screen.contains("showing pages 1–3 of 12 (max_pages 5)"),
        "{screen}"
    );
    assert!(!screen.contains("requests blocked"), "{screen}");
    insta::assert_snapshot!("render_pdf_capped_80x24", screen);
}

/// A sandboxed PDF whose pages all fit shows neither notice.
#[test]
fn a_whole_sandboxed_pdf_is_quiet() {
    let info = PdfInfo {
        pages_rendered: 2,
        pages_total: 2,
        max_pages: 5,
        sandboxed: true,
    };
    let screen = draw_picture(pdf_render(pdf_page(470, 600, info)));
    assert!(!screen.contains("no network sandbox"), "{screen}");
    assert!(!screen.contains("showing pages"), "{screen}");
    assert!(screen.contains("PDF · 470 × 600 px"), "{screen}");
}

/// A worker that could not start is named, not shown as a generic failure.
#[test]
fn a_worker_spawn_failure_is_named() {
    let mut p = pending_pane(&response("%PDF-1.5"));
    answer(
        &mut p,
        Err(RenderFailure {
            category: Some(Category::Pdf),
            message: "PDF worker could not start (No such file or directory (os error 2))".into(),
            alternatives: vec![(TEXT_ID, "Decoded body")],
            renderer: Some("PDF (hayro)"),
        }),
    );
    let screen = draw(&p).0;
    assert!(screen.contains("PDF · PDF (hayro)"), "{screen}");
    assert!(screen.contains("✗ PDF worker could not start"), "{screen}");
    insta::assert_snapshot!("render_pdf_worker_failed_80x24", screen);
}
