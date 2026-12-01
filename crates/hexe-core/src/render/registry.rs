//! The renderers compiled into this build, and how a [`Choice`] resolves
//! to one of them.
//!
//! [`KNOWN`] lists every renderer id hexe defines, compiled in or not, in
//! `auto` priority order per category (design §5). Config validation
//! accepts exactly these ids, so `html = "html.chromium"` in a build
//! without the `render-chromium` feature is a valid setting that falls back
//! with "not compiled in" rather than an unknown value.
//!
//! Resolution never picks a less isolated way of running the same
//! renderer: a renderer is either available as built (sandbox and all) or
//! skipped, and the fallback is the next one in `auto` order.

use std::sync::Arc;

use super::{
    Availability, Category, Choice, HtmlSourceRenderer, HtmlTextRenderer, ImageRenderer, RenderEnv,
    Renderer, SvgRenderer, SvgSourceRenderer, TextRenderer, Why, TEXT_ID,
};

/// A renderer id hexe defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownRenderer {
    /// The id (`html.text`).
    pub id: &'static str,
    /// Display name (`HTML text`).
    pub name: &'static str,
    /// What it renders.
    pub categories: &'static [Category],
}

const ALL_CATEGORIES: &[Category] = &Category::ALL;

/// Every renderer id, in `auto` priority order (`body`, which renders
/// everything, last).
pub const KNOWN: [KnownRenderer; 11] = [
    KnownRenderer {
        id: "image",
        name: "Image",
        categories: &[Category::RasterImage],
    },
    KnownRenderer {
        id: "svg",
        name: "SVG",
        categories: &[Category::Svg],
    },
    KnownRenderer {
        id: "svg.source",
        name: "SVG source",
        categories: &[Category::Svg],
    },
    KnownRenderer {
        id: "html.chromium",
        name: "Chromium",
        categories: &[Category::Html],
    },
    KnownRenderer {
        id: "html.text",
        name: "HTML text",
        categories: &[Category::Html],
    },
    KnownRenderer {
        id: "html.source",
        name: "HTML source",
        categories: &[Category::Html],
    },
    KnownRenderer {
        id: "pdf.hayro",
        name: "PDF (hayro)",
        categories: &[Category::Pdf],
    },
    KnownRenderer {
        id: "pdf.pdfium",
        name: "PDF (pdfium)",
        categories: &[Category::Pdf],
    },
    KnownRenderer {
        id: "pdf.mupdf",
        name: "PDF (MuPDF)",
        categories: &[Category::Pdf],
    },
    KnownRenderer {
        id: "pdf.text",
        name: "PDF text",
        categories: &[Category::Pdf],
    },
    KnownRenderer {
        id: TEXT_ID,
        name: "Decoded body",
        categories: ALL_CATEGORIES,
    },
];

/// The known renderer with this id.
pub fn known(id: &str) -> Option<&'static KnownRenderer> {
    KNOWN.iter().find(|k| k.id == id)
}

/// A resolved choice.
#[derive(Debug, Clone)]
pub struct Resolution {
    /// The renderer to run.
    pub renderer: Arc<dyn Renderer>,
    /// The renderer asked for and why it is not used, when this is a
    /// fallback.
    pub fell_back_from: Option<(String, Why)>,
}

/// The compiled-in renderers, in `auto` priority order.
#[derive(Debug, Clone)]
pub struct RenderRegistry {
    renderers: Vec<Arc<dyn Renderer>>,
}

impl Default for RenderRegistry {
    fn default() -> Self {
        Self::compiled()
    }
}

impl RenderRegistry {
    /// Every renderer this build has.
    pub fn compiled() -> Self {
        // `auto` order within a category follows [`KNOWN`].
        let mut renderers: Vec<Arc<dyn Renderer>> = vec![
            Arc::new(ImageRenderer),
            Arc::new(SvgRenderer),
            Arc::new(SvgSourceRenderer),
        ];
        #[cfg(feature = "render-chromium")]
        renderers.push(Arc::new(super::ChromiumRenderer::new()));
        renderers.extend([
            Arc::new(HtmlTextRenderer) as Arc<dyn Renderer>,
            Arc::new(HtmlSourceRenderer),
        ]);
        // PDF renderers sit before `body` in `auto` order, as in KNOWN:
        // hayro (pixels), the pdfium/mupdf feature seams (R8, always
        // unavailable stubs), then pdf.text (R8), then body.
        #[cfg(feature = "render-pdf-hayro")]
        renderers.push(Arc::new(super::PdfHayroRenderer::new()));
        #[cfg(feature = "render-pdf-pdfium")]
        renderers.push(Arc::new(super::pdf_stub::PdfStubRenderer::pdfium()));
        #[cfg(feature = "render-pdf-mupdf")]
        renderers.push(Arc::new(super::pdf_stub::PdfStubRenderer::mupdf()));
        #[cfg(feature = "render-pdf-hayro")]
        renderers.push(Arc::new(super::PdfTextRenderer::new()));
        renderers.push(Arc::new(TextRenderer));
        Self::with(renderers)
    }

    /// A registry of exactly these renderers, in this priority order
    /// (tests; later items inject fakes).
    pub fn with(renderers: Vec<Arc<dyn Renderer>>) -> Self {
        Self { renderers }
    }

    /// Every renderer, available or not.
    pub fn all(&self) -> &[Arc<dyn Renderer>] {
        &self.renderers
    }

    /// The renderer with this id, if compiled in.
    pub fn get(&self, id: &str) -> Option<&Arc<dyn Renderer>> {
        self.renderers.iter().find(|r| r.id() == id)
    }

    /// The renderers that can show `c` in `env`, in priority order (what
    /// the quick switch and the palette offer).
    pub fn available_for(&self, c: Category, env: &RenderEnv) -> Vec<Arc<dyn Renderer>> {
        self.renderers
            .iter()
            .filter(|r| r.categories().contains(&c) && r.availability(env).is_available())
            .cloned()
            .collect()
    }

    /// Why renderer `id` cannot show `c` in `env`, or `None` if it can.
    pub fn why_not(&self, id: &str, c: Category, env: &RenderEnv) -> Option<Why> {
        let Some(k) = known(id) else {
            return Some(Why::Unknown);
        };
        if !k.categories.contains(&c) {
            return Some(Why::WrongCategory(c));
        }
        match self.get(id) {
            None => Some(Why::FeatureNotCompiled),
            Some(r) => match r.availability(env) {
                Availability::Available => None,
                Availability::Unavailable(why) => Some(why),
            },
        }
    }

    /// Resolves `choice` for `c`: `None` for [`Choice::Off`] (or when
    /// nothing at all can show `c`); otherwise the chosen renderer, or the
    /// first available one in `auto` order with the reason for the
    /// fallback. Without a pixel protocol `auto` passes over the renderers
    /// that want one ([`Renderer::needs_graphics`]) while another can show
    /// `c`; they stay available to an explicit choice (CQ-13).
    pub fn resolve(&self, c: Category, choice: &Choice, env: &RenderEnv) -> Option<Resolution> {
        let fell_back_from = match choice {
            Choice::Off => return None,
            Choice::Auto => None,
            Choice::Renderer(id) => match self.why_not(id, c, env) {
                None => {
                    let renderer = Arc::clone(self.get(id)?);
                    return Some(Resolution {
                        renderer,
                        fell_back_from: None,
                    });
                }
                Some(why) => Some((id.clone(), why)),
            },
        };
        let available = self.available_for(c, env);
        let renderer = available
            .iter()
            .find(|r| env.has_pixels() || !r.needs_graphics())
            .or_else(|| available.first())
            .cloned()?;
        Some(Resolution {
            renderer,
            fell_back_from,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Limits, RenderError, RenderFuture, RenderInput};
    use tokio_util::sync::CancellationToken;

    /// A pixel renderer that needs a graphics protocol.
    #[derive(Debug)]
    struct Pixels;

    impl Renderer for Pixels {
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
        fn render(&self, _: RenderInput, _: &Limits, _: CancellationToken) -> RenderFuture {
            Box::pin(async { Err(RenderError::Cancelled) })
        }
    }

    fn env(g: crate::render::GraphicsProtocol) -> RenderEnv {
        RenderEnv {
            graphics: g,
            ..RenderEnv::default()
        }
    }

    #[test]
    fn known_ids_are_unique_and_body_renders_everything() {
        let mut ids: Vec<_> = KNOWN.iter().map(|k| k.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), KNOWN.len());
        assert_eq!(known(TEXT_ID).map(|k| k.categories.len()), Some(5));
        // Every compiled renderer is a known one with the same categories.
        for r in RenderRegistry::compiled().all() {
            let k = known(r.id()).expect("compiled renderers are known");
            assert_eq!(k.categories, r.categories());
            assert_eq!(k.name, r.name());
        }
    }

    #[test]
    fn auto_takes_the_first_available() {
        use crate::render::GraphicsProtocol as G;
        let reg = RenderRegistry::with(vec![Arc::new(Pixels), Arc::new(TextRenderer)]);
        let r = reg
            .resolve(Category::Html, &Choice::Auto, &env(G::Kitty))
            .expect("resolves");
        assert_eq!(r.renderer.id(), "html.chromium");
        assert!(r.fell_back_from.is_none());
        let r = reg
            .resolve(Category::Html, &Choice::Auto, &env(G::Halfblocks))
            .expect("resolves");
        assert_eq!(r.renderer.id(), TEXT_ID);
        assert!(r.fell_back_from.is_none(), "auto never reports a fallback");
    }

    /// CQ-13: half blocks are a way to show a page or a PDF, as they are
    /// for images. A pixel renderer is offered and an explicit choice gets
    /// it; only `auto` prefers a renderer that needs no pixels.
    #[test]
    fn half_blocks_keep_pixel_renderers_available_cq13() {
        use crate::render::GraphicsProtocol as G;
        let reg = RenderRegistry::with(vec![Arc::new(Pixels), Arc::new(TextRenderer)]);
        let e = env(G::Halfblocks);
        assert_eq!(
            reg.available_for(Category::Html, &e)
                .iter()
                .map(|r| r.id())
                .collect::<Vec<_>>(),
            ["html.chromium", TEXT_ID]
        );
        assert_eq!(reg.why_not("html.chromium", Category::Html, &e), None);
        let r = reg
            .resolve(
                Category::Html,
                &Choice::Renderer("html.chromium".into()),
                &e,
            )
            .expect("resolves");
        assert_eq!(r.renderer.id(), "html.chromium");
        assert!(r.fell_back_from.is_none());
        // Alone, it is what `auto` takes too.
        let only = RenderRegistry::with(vec![Arc::new(Pixels)]);
        let r = only
            .resolve(Category::Html, &Choice::Auto, &e)
            .expect("resolves");
        assert_eq!(r.renderer.id(), "html.chromium");
        // The compiled renderers: none is switched off by half blocks.
        let compiled = RenderRegistry::compiled();
        for r in compiled.all() {
            assert_ne!(
                r.availability(&e),
                Availability::Unavailable(Why::NoGraphicsProtocol),
                "{}",
                r.id()
            );
            assert_eq!(
                r.availability(&e),
                r.availability(&env(G::Kitty)),
                "{}",
                r.id()
            );
        }
    }

    #[test]
    fn unavailable_choices_fall_back_with_a_reason() {
        use crate::render::GraphicsProtocol as G;
        let reg = RenderRegistry::compiled();
        let e = env(G::Halfblocks);
        let r = reg
            .resolve(
                Category::Html,
                &Choice::Renderer("html.chromium".into()),
                &e,
            )
            .expect("resolves");
        // Without the feature it is not compiled in. With it, half blocks
        // do not rule it out (CQ-13): it is the renderer wherever the
        // browser and its sandbox are found, and the fallback names what
        // this host lacks (never the missing pixel protocol).
        let why = reg.why_not("html.chromium", Category::Html, &e);
        assert_ne!(why, Some(Why::NoGraphicsProtocol));
        assert_eq!(
            why,
            reg.why_not("html.chromium", Category::Html, &env(G::Kitty)),
            "half blocks change nothing"
        );
        #[cfg(not(feature = "render-chromium"))]
        assert_eq!(why, Some(Why::FeatureNotCompiled));
        #[cfg(all(feature = "render-chromium", not(target_os = "linux")))]
        assert_eq!(
            why,
            Some(Why::SandboxUnavailable {
                detail: crate::render::chromium::NOT_LINUX.into(),
            })
        );
        let why = why.map(|w| ("html.chromium".to_owned(), w));
        let shown = if why.is_some() {
            crate::render::HTML_TEXT_ID
        } else {
            "html.chromium"
        };
        assert_eq!(r.renderer.id(), shown);
        assert_eq!(r.fell_back_from, why);
        // A renderer for another category, and an id nobody defines.
        let r = reg
            .resolve(Category::Pdf, &Choice::Renderer("svg".into()), &e)
            .expect("falls back");
        assert_eq!(
            r.fell_back_from,
            Some(("svg".into(), Why::WrongCategory(Category::Pdf)))
        );
        let r = reg
            .resolve(Category::Pdf, &Choice::Renderer("nope".into()), &e)
            .expect("falls back");
        assert_eq!(r.fell_back_from, Some(("nope".into(), Why::Unknown)));
        // Explicitly chosen and available: no fallback.
        let r = reg
            .resolve(Category::Other, &Choice::Renderer(TEXT_ID.into()), &e)
            .expect("resolves");
        assert!(r.fell_back_from.is_none());
        assert!(reg.resolve(Category::Html, &Choice::Off, &e).is_none());
    }

    #[test]
    fn choices_parse_per_category() {
        assert_eq!(Choice::parse("auto", Category::Html), Some(Choice::Auto));
        assert_eq!(Choice::parse("off", Category::Pdf), Some(Choice::Off));
        assert_eq!(
            Choice::parse("html.chromium", Category::Html),
            Some(Choice::Renderer("html.chromium".into()))
        );
        assert_eq!(Choice::parse("html.chromium", Category::Pdf), None);
        assert_eq!(Choice::parse("chrome", Category::Html), None);
        assert_eq!(
            Choice::parse(TEXT_ID, Category::Svg),
            Some(Choice::Renderer(TEXT_ID.into()))
        );
    }
}
