//! The PDF rasterisation itself (R7): [`hayro`] parses the document and
//! draws each page to a pixmap; this module clamps the work to the caps,
//! composites the pages top to bottom into one white canvas and PNG-encodes
//! it. It runs **only inside the sandboxed worker process**
//! ([`super::worker`]); the parent never calls it.
//!
//! hayro is a pure-Rust rasteriser (`#![forbid(unsafe_code)]`) that
//! interprets page content streams and nothing else: it has no JavaScript
//! engine, does not submit forms, does not act on `/OpenAction`,
//! `/Launch`, `/URI` or `/GoToR`, and never extracts or opens embedded
//! files — so those attack surfaces are simply absent, not merely disabled.
//! The only resources it reads are embedded fonts and the standard-14 fonts
//! baked into the binary (`embed-fonts`); [`settings`] uses the default
//! resolver, which never touches the filesystem.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use hayro::{render, InterpreterSettings, Pdf, RenderSettings};

use super::proto::{WorkerRequest, WorkerResponse};

/// White gap drawn between stacked pages, pixels.
const PAGE_GAP: u32 = 10;

/// Tallest composite the worker will build, pixels (the parent's image
/// decoder also refuses anything over its own [`crate::render::image::
/// MAX_DIMENSION`]; this keeps the worker well under it).
const MAX_COMPOSITE_HEIGHT: u32 = 16_384;

/// PDF user-space units per inch (a point).
const POINTS_PER_INCH: f32 = 72.0;

/// A rendered page: its pixels (straight RGBA8, row-major) and size.
struct RenderedPage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Interpreter settings for the worker: the default resolver (embedded
/// standard-14 fonts only, no filesystem) and a silent warning sink.
fn settings() -> InterpreterSettings {
    InterpreterSettings::default()
}

/// Renders page `idx` of `pdf` at scale `s` into a straight-RGBA buffer,
/// catching any panic from the rasteriser so one bad page cannot abort the
/// worker. The [`hayro::hayro_syntax::page::Page`] type is never named: the
/// page is only ever borrowed inside the closure.
fn rasterise(pdf: &Pdf, idx: usize, s: f32) -> Option<RenderedPage> {
    let settings = settings();
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let pages = pdf.pages();
        let page = pages.get(idx)?;
        let pixmap = render(
            page,
            &settings,
            &RenderSettings {
                x_scale: s,
                y_scale: s,
                width: None,
                height: None,
            },
        );
        Some((pixmap.width(), pixmap.height(), pixmap.take_u8()))
    }));
    match result {
        Ok(Some((w, h, rgba))) if w > 0 && h > 0 && rgba.len() == w as usize * h as usize * 4 => {
            Some(RenderedPage {
                width: u32::from(w),
                height: u32::from(h),
                rgba,
            })
        }
        _ => None,
    }
}

/// Picks the per-page scale: start from the requested DPI, then shrink so
/// the page is no wider than `max_side` and no larger in area than
/// `max_total_pixels` (so the first page always fits on its own).
fn page_scale(dims: (f32, f32), dpi: u32, max_side: u32, max_total_pixels: u32) -> f32 {
    let (pw, ph) = dims;
    if pw <= 0.0 || ph <= 0.0 {
        return 0.0;
    }
    let mut s = dpi as f32 / POINTS_PER_INCH;
    let w = pw * s;
    if w > max_side as f32 {
        s = max_side as f32 / pw;
    }
    let area = (pw * s) * (ph * s);
    if area > max_total_pixels as f32 {
        s *= (max_total_pixels as f32 / area).sqrt();
    }
    // A page taller than the height cap after the width/area clamps shrinks
    // again (a very long, thin page).
    let h = ph * s;
    if h > MAX_COMPOSITE_HEIGHT as f32 {
        s *= MAX_COMPOSITE_HEIGHT as f32 / h;
    }
    s.max(0.0)
}

/// Why the worker could not produce an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderFault {
    /// The bytes are not a PDF hayro can parse.
    Parse,
    /// The PDF has no pages, or none could be rendered.
    NoPages,
    /// The composite could not be PNG-encoded.
    Encode(String),
}

impl std::fmt::Display for RenderFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderFault::Parse => f.write_str("could not parse the PDF"),
            RenderFault::NoPages => f.write_str("the PDF has no renderable pages"),
            RenderFault::Encode(e) => write!(f, "could not encode the render: {e}"),
        }
    }
}

/// Rasterises `req` to a composite PNG, enforcing every cap. Pure: no I/O,
/// no network, no panics escape.
pub fn render_request(req: &WorkerRequest) -> Result<WorkerResponse, RenderFault> {
    let max_pages = req.max_pages.max(1);
    let max_side = req.max_side.max(1);
    let max_total_pixels = req.max_total_pixels.max(1);

    let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(req.pdf.clone());
    // hayro returns `Err` on anything it cannot parse; wrap the whole parse
    // in `catch_unwind` as a belt-and-braces against a panic on malformed
    // cross-reference tables.
    let pdf = match std::panic::catch_unwind(AssertUnwindSafe(|| Pdf::new(data))) {
        Ok(Ok(pdf)) => pdf,
        _ => return Err(RenderFault::Parse),
    };
    let pages_total = pdf.pages().len() as u32;

    let mut rendered: Vec<RenderedPage> = Vec::new();
    // Exact composite height so far (page heights plus the gaps between
    // them) and the running canvas width (the widest page). The budget is
    // on the *canvas* area, `comp_w * cum_height`, not the sum of page
    // areas: white padding around narrower pages counts, so the parent's
    // decoder (which caps at the same pixel budget) never rejects the PNG.
    let mut cum_height: u64 = 0;
    let mut comp_w: u32 = 0;
    for idx in 0..pages_total.min(max_pages) as usize {
        let dims = match std::panic::catch_unwind(AssertUnwindSafe(|| {
            pdf.pages().get(idx).map(|p| p.render_dimensions())
        })) {
            Ok(Some(d)) => d,
            _ => continue,
        };
        let s = page_scale(dims, req.dpi, max_side, max_total_pixels);
        if s <= 0.0 {
            continue;
        }
        let Some(page_img) = rasterise(&pdf, idx, s) else {
            continue;
        };
        let gap = if rendered.is_empty() {
            0
        } else {
            u64::from(PAGE_GAP)
        };
        let new_comp_w = comp_w.max(page_img.width);
        let new_height = cum_height + gap + u64::from(page_img.height);
        let canvas = u64::from(new_comp_w) * new_height;
        // The first page is already clamped by `page_scale` to fit the
        // area and height budgets on its own; a later page that would push
        // the canvas over either is dropped, and the rest with it (they are
        // only going to get further down the composite).
        if !rendered.is_empty()
            && (canvas > u64::from(max_total_pixels)
                || new_height > u64::from(MAX_COMPOSITE_HEIGHT))
        {
            break;
        }
        comp_w = new_comp_w;
        cum_height = new_height;
        rendered.push(page_img);
    }

    if rendered.is_empty() {
        return Err(RenderFault::NoPages);
    }

    let composite = composite(&rendered, comp_w);
    let png = encode_png(&composite).map_err(RenderFault::Encode)?;
    Ok(WorkerResponse {
        png,
        pages_rendered: rendered.len() as u32,
        pages_total,
        width: composite.width,
        height: composite.height,
    })
}

/// A finished canvas (straight RGBA8, row-major).
struct Composite {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Stacks `pages` top to bottom on a white canvas `comp_w` wide, each page
/// centred, with [`PAGE_GAP`] between them.
fn composite(pages: &[RenderedPage], comp_w: u32) -> Composite {
    let comp_w = comp_w.max(1);
    let total_h: u32 = pages
        .iter()
        .map(|p| p.height)
        .sum::<u32>()
        .saturating_add(PAGE_GAP.saturating_mul(pages.len().saturating_sub(1) as u32))
        .clamp(1, MAX_COMPOSITE_HEIGHT);
    let mut rgba = vec![0xffu8; comp_w as usize * total_h as usize * 4];
    let mut y: u32 = 0;
    for page in pages {
        if y >= total_h {
            break;
        }
        let x0 = (comp_w.saturating_sub(page.width)) / 2;
        let rows = page.height.min(total_h - y);
        for row in 0..rows {
            let src = (row as usize) * page.width as usize * 4;
            let dst = ((y + row) as usize * comp_w as usize + x0 as usize) * 4;
            let len = page.width as usize * 4;
            if let (Some(s), Some(d)) =
                (page.rgba.get(src..src + len), rgba.get_mut(dst..dst + len))
            {
                d.copy_from_slice(s);
            }
        }
        y = y.saturating_add(page.height).saturating_add(PAGE_GAP);
    }
    Composite {
        width: comp_w,
        height: total_h,
        rgba,
    }
}

/// PNG-encodes a composite.
fn encode_png(c: &Composite) -> Result<Vec<u8>, String> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&c.rgba, c.width, c.height, ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    Ok(png)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal one-page PDF (300×200 pt) with text and a filled rectangle.
    pub(crate) fn sample_pdf() -> Vec<u8> {
        let stream = b"BT /F1 24 Tf 40 120 Td (Hello hexe PDF) Tj ET\n0 0 1 rg 40 40 200 40 re f";
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
            [
                format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes(),
                stream.to_vec(),
                b"\nendstream".to_vec(),
            ]
            .concat(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offs = Vec::new();
        for (i, body) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF",
                objs.len() + 1,
                xref
            )
            .as_bytes(),
        );
        out
    }

    fn req(pdf: Vec<u8>) -> WorkerRequest {
        WorkerRequest {
            mode: crate::render::pdf::proto::WorkerMode::Render,
            max_pages: 5,
            dpi: 110,
            max_total_pixels: 16 * 1024 * 1024,
            max_side: 2048,
            pdf,
        }
    }

    #[test]
    fn renders_a_valid_pdf_to_a_png() {
        let res = render_request(&req(sample_pdf())).expect("render");
        assert_eq!(res.pages_rendered, 1);
        assert_eq!(res.pages_total, 1);
        // 300×200 pt at 110 DPI ≈ 458×305.
        assert!(res.width > 400 && res.width < 520, "width {}", res.width);
        assert!(
            res.height > 260 && res.height < 360,
            "height {}",
            res.height
        );
        assert_eq!(&res.png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn hostile_inputs_fault_cleanly_without_panicking() {
        for bytes in [
            Vec::new(),
            b"%PDF-1.4\n not really a pdf".to_vec(),
            vec![0u8; 4096],
            b"%PDF-".to_vec(),
        ] {
            let r = render_request(&req(bytes));
            assert!(matches!(r, Err(RenderFault::Parse | RenderFault::NoPages)));
        }
    }

    #[test]
    fn dpi_and_side_caps_shrink_the_output() {
        // A huge DPI is clamped by max_side.
        let mut r = req(sample_pdf());
        r.dpi = 200;
        r.max_side = 256;
        let res = render_request(&r).expect("render");
        assert!(res.width <= 256, "width {}", res.width);
    }

    #[test]
    fn total_pixel_cap_bounds_a_single_page() {
        let mut r = req(sample_pdf());
        r.dpi = 200;
        r.max_total_pixels = 10_000;
        let res = render_request(&r).expect("render");
        assert!(
            u64::from(res.width) * u64::from(res.height)
                <= 10_000 + res.width as u64 * PAGE_GAP as u64,
            "{}x{}",
            res.width,
            res.height
        );
    }
}
