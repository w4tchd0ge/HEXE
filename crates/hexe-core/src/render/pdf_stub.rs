//! Feature seam for further PDF engines (R8): `pdf.pdfium` and `pdf.mupdf`.
//!
//! These ids are part of the renderer registry ([`super::registry::KNOWN`])
//! and the `[render.renderer] pdf` setting, but their engine support is
//! **not implemented** in this release — R8 ships `pdf.text` and the
//! selection seam, not a pdfium/MuPDF integration. Enabling the cargo
//! feature `render-pdf-pdfium` or `render-pdf-mupdf` registers a stub here
//! that always reports itself unavailable with a reason, so:
//!
//! - `auto` skips it and falls through to `pdf.hayro` / `pdf.text` / `body`;
//! - picking it explicitly shows one honest line (`pdfium engine is not
//!   built in this release …`), never a crash and never a silent no-op.
//!
//! No pdfium or MuPDF dependency is pulled in: the features are deliberately
//! empty of deps (see `Cargo.toml`). In particular **MuPDF is AGPL-3.0** and
//! must never reach a default build, a release binary or `cargo install`
//! defaults; the feature exists only so the id and docs have a home.

use tokio_util::sync::CancellationToken;

use super::{
    Availability, Category, Limits, RenderEnv, RenderError, RenderFuture, RenderInput, Renderer,
    Why,
};

/// Id of the pdfium engine seam.
pub const PDF_PDFIUM_ID: &str = "pdf.pdfium";

/// Id of the MuPDF engine seam.
pub const PDF_MUPDF_ID: &str = "pdf.mupdf";

/// A not-yet-built PDF engine (R8 seam): reports why it cannot run and
/// renders nothing.
#[derive(Debug, Clone, Copy)]
pub struct PdfStubRenderer {
    id: &'static str,
    name: &'static str,
    reason: &'static str,
}

impl PdfStubRenderer {
    /// The pdfium seam (needs the system `libpdfium` shared library).
    #[cfg(feature = "render-pdf-pdfium")]
    pub fn pdfium() -> Self {
        Self {
            id: PDF_PDFIUM_ID,
            name: "PDF (pdfium)",
            reason: "pdfium engine is not built in this release \
                     (would need the system libpdfium library; see docs/CONFIG.md)",
        }
    }

    /// The MuPDF seam (AGPL-3.0; opt-in only, never in default builds).
    #[cfg(feature = "render-pdf-mupdf")]
    pub fn mupdf() -> Self {
        Self {
            id: PDF_MUPDF_ID,
            name: "PDF (MuPDF)",
            reason: "MuPDF engine is not built in this release \
                     (AGPL-3.0, opt-in only; see docs/CONFIG.md)",
        }
    }
}

impl Renderer for PdfStubRenderer {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Pdf]
    }

    fn needs_graphics(&self) -> bool {
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Unavailable(Why::NotBuilt {
            detail: self.reason.to_owned(),
        })
    }

    fn render(
        &self,
        _input: RenderInput,
        _limits: &Limits,
        _cancel: CancellationToken,
    ) -> RenderFuture {
        let why = Why::NotBuilt {
            detail: self.reason.to_owned(),
        };
        Box::pin(async move { Err(RenderError::Unavailable(why)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stubs_are_always_unavailable_with_a_reason() {
        #[cfg(feature = "render-pdf-pdfium")]
        {
            let r = PdfStubRenderer::pdfium();
            assert_eq!(r.id(), PDF_PDFIUM_ID);
            assert_eq!(r.categories(), &[Category::Pdf]);
            assert!(matches!(
                r.availability(&RenderEnv::default()),
                Availability::Unavailable(Why::NotBuilt { .. })
            ));
        }
        #[cfg(feature = "render-pdf-mupdf")]
        {
            let r = PdfStubRenderer::mupdf();
            assert_eq!(r.id(), PDF_MUPDF_ID);
            assert!(matches!(
                r.availability(&RenderEnv::default()),
                Availability::Unavailable(Why::NotBuilt { .. })
            ));
        }
    }
}
