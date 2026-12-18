//! Render tab core (checklist R2, design `docs/design/render-tab.md`):
//! renderer trait, registry, settings with hard maxima, the magic-byte
//! classifier, the byte-bounded cache and the [`RenderService`] pipeline.
//!
//! Terminal-free (CLAUDE.md rule 1): output is either pixels
//! ([`PixelPage`]) or core-side styled text ([`StyledText`]) that the TUI
//! maps onto its theme; "a graphics protocol exists" arrives as a plain
//! field of [`RenderEnv`], filled in by the TUI from its terminal probe.
//!
//! # Hostile input
//!
//! Every response body is attacker-controlled. The pipeline therefore
//! classifies by **magic bytes on the decoded body** ([`classify`]);
//! `Content-Type` is a hint that is shown, never trusted. Limits are
//! [`Limits`] values that settings may only *lower*: every maximum is a
//! `HARD_MAX_*` constant here and [`Limits::clamped`] enforces it, so no
//! configuration can raise a cap. Isolation (sandbox, JavaScript, network)
//! is not a setting at all: [`RenderSettings`] has no field for it.
//!
//! # Pieces
//!
//! - [`classify`]: decoded bytes → [`Category`].
//! - [`Renderer`]: one backend (`image`, `svg`, `svg.source`, `html.text`,
//!   `html.source`, `body`, `html.chromium` with the cargo feature
//!   `render-chromium`; later `pdf.hayro`, …), with runtime
//!   [`Availability`].
//! - [`RenderRegistry`]: the compiled-in renderers in `auto` priority order;
//!   resolves a [`Choice`] to a renderer, falling back (never to a less
//!   isolated variant) with a [`Why`].
//! - [`RenderCache`]: an LRU bounded by bytes.
//! - [`RenderService`]: decode (R1) → classify → resolve → render with a
//!   hard timeout → cache. Runs on tokio; CPU work goes to the blocking
//!   pool, never the caller's thread.

pub mod cache;
pub mod charset;
#[cfg(feature = "render-chromium")]
pub mod chromium;
pub mod classify;
pub mod html;
pub mod image;
pub mod image_source;
#[cfg(feature = "render-pdf-hayro")]
pub mod pdf;
/// Feature seam for further PDF engines (R8): `pdf.pdfium`, `pdf.mupdf`.
#[cfg(any(feature = "render-pdf-pdfium", feature = "render-pdf-mupdf"))]
pub mod pdf_stub;
pub mod project_keys;
pub mod registry;
pub mod service;
pub mod svg;
pub mod svg_budget;
pub mod text;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

pub use tokio_util::sync::CancellationToken;

pub use cache::{CacheKey, RenderCache};
#[cfg(feature = "render-chromium")]
pub use chromium::{ChromiumRenderer, CHROMIUM_ID};
pub use classify::{
    classify, classify_with_charset, hinted_category, image_mime, is_image, CLASSIFY_WINDOW,
};
pub use html::{HtmlSourceRenderer, HtmlTextRenderer, HTML_SOURCE_ID, HTML_TEXT_ID};
pub use image::{ImageRenderer, IMAGE_ID};
pub use image_source::{
    resolve as resolve_image, FetchLimits, HistoryImageSource, ImageFuture, ImageOrigin,
    ImageSource, ResolvedImage,
};
#[cfg(feature = "render-pdf-hayro")]
pub use pdf::{PdfHayroRenderer, PdfTextRenderer, PDF_HAYRO_ID, PDF_TEXT_ID};
#[cfg(any(feature = "render-pdf-pdfium", feature = "render-pdf-mupdf"))]
pub use pdf_stub::PdfStubRenderer;
pub use registry::{known, KnownRenderer, RenderRegistry, Resolution, KNOWN};
pub use service::{RenderFailure, RenderRequest, RenderService, Rendered};
pub use svg::{SvgRenderer, SvgSourceRenderer, SVG_ID, SVG_SOURCE_ID};
pub use text::{TextRenderer, TEXT_ID};

const MIB: u64 = 1024 * 1024;

/// Hard maximum of `[render.limits] max_body_mb.html`, bytes.
pub const HARD_MAX_BODY_HTML: u64 = 16 * MIB;
/// Hard maximum of `[render.limits] max_body_mb.svg`, bytes.
pub const HARD_MAX_BODY_SVG: u64 = 8 * MIB;
/// Hard maximum of `[render.limits] max_body_mb.pdf`, bytes (design §4.8:
/// input ≤ 32 MiB).
pub const HARD_MAX_BODY_PDF: u64 = 32 * MIB;
/// Hard maximum of `[render.limits] max_body_mb.image`, bytes.
pub const HARD_MAX_BODY_IMAGE: u64 = 32 * MIB;
/// Hard maximum of `[render.limits] max_images` (per render).
pub const HARD_MAX_IMAGES: u32 = 200;
/// Hard maximum of `[render.chromium] timeout_secs`; also the per-render
/// timeout of every renderer.
pub const HARD_MAX_TIMEOUT: Duration = Duration::from_secs(30);
/// Hard maximum of `[render.pdf] max_pages`.
pub const HARD_MAX_PDF_PAGES: u32 = 20;
/// Hard maximum of `[render.pdf] dpi`.
pub const HARD_MAX_PDF_DPI: u32 = 200;
/// Lowest `[render.pdf] dpi` (a smaller one renders nothing legible).
pub const MIN_PDF_DPI: u32 = 36;
/// Hard maximum of `[render] cache_mb`, bytes.
pub const HARD_MAX_CACHE: u64 = 1024 * MIB;
/// Smallest and largest explicit `[render.chromium] viewport`, pixels.
pub const VIEWPORT_PX: std::ops::RangeInclusive<u16> = 320..=2560;
/// Most decoded bytes the `body` text renderer shows (the rest is cut with
/// a note, like the editor's 256 KiB view).
pub const TEXT_MAX_BYTES: usize = 256 * 1024;
/// Text width (cells) a reflowing renderer lays out for when the front end
/// does not say ([`RenderInput::width`] 0).
pub const DEFAULT_TEXT_WIDTH: u16 = 100;
/// Narrowest and widest text layout, cells (a request outside is clamped).
pub const TEXT_WIDTH: std::ops::RangeInclusive<u16> = 20..=400;
/// Bytes the cache charges per heap allocation on top of its size
/// (allocator headers and rounding), see [`RenderOutput::cost`].
pub const ALLOC_OVERHEAD: usize = 16;

/// What kind of content a decoded body is, by its magic bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    /// PNG, JPEG, GIF, WebP, BMP, ICO.
    RasterImage,
    /// An SVG document.
    Svg,
    /// An HTML document.
    Html,
    /// A PDF document.
    Pdf,
    /// Anything else ("not renderable"; the `body` renderer still shows it
    /// as text or hex).
    Other,
}

impl Category {
    /// Every category.
    pub const ALL: [Category; 5] = [
        Category::RasterImage,
        Category::Svg,
        Category::Html,
        Category::Pdf,
        Category::Other,
    ];

    /// The categories with a `[render.renderer]` key.
    pub const CONFIGURABLE: [Category; 4] = [
        Category::RasterImage,
        Category::Svg,
        Category::Html,
        Category::Pdf,
    ];

    /// The `[render.renderer]` / `max_body_mb` key (`image`, `svg`, …).
    pub fn key(self) -> &'static str {
        match self {
            Category::RasterImage => "image",
            Category::Svg => "svg",
            Category::Html => "html",
            Category::Pdf => "pdf",
            Category::Other => "other",
        }
    }

    /// Display name (`HTML`, `image`).
    pub fn title(self) -> &'static str {
        match self {
            Category::RasterImage => "image",
            Category::Svg => "SVG",
            Category::Html => "HTML",
            Category::Pdf => "PDF",
            Category::Other => "other",
        }
    }

    /// The category with this config key.
    pub fn from_key(key: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.key() == key)
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.title())
    }
}

/// The terminal's graphics protocol, as the TUI detected or was told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GraphicsProtocol {
    /// No pixel protocol: Unicode half blocks only.
    #[default]
    Halfblocks,
    /// DEC Sixel.
    Sixel,
    /// The kitty graphics protocol.
    Kitty,
    /// iTerm2's inline images.
    Iterm2,
}

impl GraphicsProtocol {
    /// The `[render] graphics` value naming it.
    pub fn key(self) -> &'static str {
        match self {
            GraphicsProtocol::Halfblocks => "halfblocks",
            GraphicsProtocol::Sixel => "sixel",
            GraphicsProtocol::Kitty => "kitty",
            GraphicsProtocol::Iterm2 => "iterm2",
        }
    }
}

/// What renderers may assume about the front end (filled by the TUI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RenderEnv {
    /// The protocol pixel output is drawn with.
    pub graphics: GraphicsProtocol,
    /// One terminal cell in pixels, `(width, height)` (`(0, 0)`: not
    /// known). Page renderers size their viewport from it.
    pub cell_px: (u16, u16),
}

impl RenderEnv {
    /// True when real pixels can be shown (not just half blocks).
    pub fn has_pixels(&self) -> bool {
        self.graphics != GraphicsProtocol::Halfblocks
    }
}

/// Why a renderer cannot run here.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Why {
    /// Its cargo feature is not compiled in.
    FeatureNotCompiled,
    /// The renderer is a reserved engine seam whose build support is not
    /// implemented in this release (R8: `pdf.pdfium`, `pdf.mupdf`). The
    /// detail says what it would need.
    NotBuilt {
        /// A one-line reason, shown as the fallback notice.
        detail: String,
    },
    /// An external program it needs is missing.
    BinaryMissing {
        /// The program.
        name: String,
    },
    /// Its sandbox could not start (it never runs without one).
    SandboxUnavailable {
        /// What failed.
        detail: String,
    },
    /// It needs a graphics protocol and the terminal has none. No built-in
    /// renderer reports it since CQ-13 (half blocks show their pictures
    /// too); kept for renderers that truly cannot draw without one.
    NoGraphicsProtocol,
    /// It could not be started (or keeps crashing); retried after the
    /// settings change.
    StartFailed {
        /// What failed.
        detail: String,
    },
    /// It does not render this category.
    WrongCategory(Category),
    /// No renderer has this id.
    Unknown,
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Why::FeatureNotCompiled => f.write_str("not compiled in"),
            Why::NotBuilt { detail } => f.write_str(detail),
            Why::BinaryMissing { name } => write!(f, "{name} not found"),
            Why::SandboxUnavailable { detail } => {
                write!(f, "sandbox could not start: {detail}")
            }
            Why::NoGraphicsProtocol => f.write_str("no terminal graphics"),
            Why::StartFailed { detail } => write!(f, "could not start: {detail}"),
            Why::WrongCategory(c) => write!(f, "does not render {c}"),
            Why::Unknown => f.write_str("unknown renderer"),
        }
    }
}

/// Whether a renderer can run in this environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Availability {
    /// It can.
    Available,
    /// It cannot, and why.
    Unavailable(Why),
}

impl Availability {
    /// True if available.
    pub fn is_available(&self) -> bool {
        matches!(self, Availability::Available)
    }
}

/// A per-category renderer choice: `auto | off | <renderer id>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum Choice {
    /// The first available renderer in priority order.
    #[default]
    Auto,
    /// Do not render this category.
    Off,
    /// This renderer (falls back along `auto` when it is unavailable).
    Renderer(String),
}

impl Choice {
    /// Parses a config value; `None` if it is not `auto`, `off` or a
    /// renderer id known for `category` ([`KNOWN`]).
    pub fn parse(value: &str, category: Category) -> Option<Choice> {
        match value {
            "auto" => Some(Choice::Auto),
            "off" => Some(Choice::Off),
            id => known(id)
                .filter(|k| k.categories.contains(&category))
                .map(|k| Choice::Renderer(k.id.to_owned())),
        }
    }

    /// The config value.
    pub fn as_str(&self) -> &str {
        match self {
            Choice::Auto => "auto",
            Choice::Off => "off",
            Choice::Renderer(id) => id,
        }
    }
}

/// Per-category choices (`[render.renderer]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Choices {
    /// `image`
    pub image: Choice,
    /// `svg`
    pub svg: Choice,
    /// `html`
    pub html: Choice,
    /// `pdf`
    pub pdf: Choice,
}

impl Choices {
    /// The choice for `c` (`Other` is always `auto`: only `body` renders it).
    pub fn get(&self, c: Category) -> Choice {
        match c {
            Category::RasterImage => self.image.clone(),
            Category::Svg => self.svg.clone(),
            Category::Html => self.html.clone(),
            Category::Pdf => self.pdf.clone(),
            Category::Other => Choice::Auto,
        }
    }

    /// Sets the choice for `c` (ignored for `Other`).
    pub fn set(&mut self, c: Category, choice: Choice) {
        match c {
            Category::RasterImage => self.image = choice,
            Category::Svg => self.svg = choice,
            Category::Html => self.html = choice,
            Category::Pdf => self.pdf = choice,
            Category::Other => {}
        }
    }
}

/// Numeric caps for one render. Construct with [`Limits::default`] and
/// lower fields as needed; [`Limits::clamped`] enforces the hard maxima
/// (the service clamps whatever it is given).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Limits {
    /// Largest decoded HTML body rendered, bytes.
    pub max_body_html: u64,
    /// Largest decoded SVG body rendered, bytes.
    pub max_body_svg: u64,
    /// Largest decoded PDF body rendered, bytes.
    pub max_body_pdf: u64,
    /// Largest decoded image body rendered, bytes.
    pub max_body_image: u64,
    /// Most sub-resources (images) one render loads.
    pub max_images: u32,
    /// Wall-clock limit of one render.
    pub timeout: Duration,
    /// Most PDF pages rendered.
    pub pdf_max_pages: u32,
    /// PDF rasterisation resolution.
    pub pdf_dpi: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_body_html: 5 * MIB,
            max_body_svg: 2 * MIB,
            max_body_pdf: 32 * MIB,
            max_body_image: 16 * MIB,
            max_images: 50,
            timeout: Duration::from_secs(10),
            pdf_max_pages: 5,
            pdf_dpi: 110,
        }
    }
}

/// A limit that [`Limits::clamped`] or the settings loader changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clamped {
    /// The setting (`max_body_mb.html`).
    pub field: &'static str,
    /// What was asked for, in the setting's unit.
    pub asked: u64,
    /// What is used instead.
    pub used: u64,
}

impl Limits {
    /// The body cap for `c` (`Other` has none of its own: the `body`
    /// renderer cuts at [`TEXT_MAX_BYTES`]).
    pub fn max_body(&self, c: Category) -> Option<u64> {
        match c {
            Category::RasterImage => Some(self.max_body_image),
            Category::Svg => Some(self.max_body_svg),
            Category::Html => Some(self.max_body_html),
            Category::Pdf => Some(self.max_body_pdf),
            Category::Other => None,
        }
    }

    /// The largest body cap of any category: the decode budget, so a body
    /// over every cap is not decoded past it.
    pub fn decode_budget(&self) -> u64 {
        [
            self.max_body_html,
            self.max_body_svg,
            self.max_body_pdf,
            self.max_body_image,
            TEXT_MAX_BYTES as u64,
        ]
        .into_iter()
        .max()
        .unwrap_or(TEXT_MAX_BYTES as u64)
    }

    /// These limits with every field forced into `1..=HARD_MAX` (DPI into
    /// `MIN_PDF_DPI..=HARD_MAX_PDF_DPI`), and what had to change.
    pub fn clamped(self) -> (Limits, Vec<Clamped>) {
        let mut changed = Vec::new();
        let mut clamp = |field: &'static str, v: u64, lo: u64, hi: u64| {
            let used = v.clamp(lo, hi);
            if used != v {
                changed.push(Clamped {
                    field,
                    asked: v,
                    used,
                });
            }
            used
        };
        let secs = clamp(
            "timeout_secs",
            self.timeout.as_secs(),
            1,
            HARD_MAX_TIMEOUT.as_secs(),
        );
        let u32_of = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
        let limits = Limits {
            max_body_html: clamp(
                "max_body_mb.html",
                self.max_body_html,
                1,
                HARD_MAX_BODY_HTML,
            ),
            max_body_svg: clamp("max_body_mb.svg", self.max_body_svg, 1, HARD_MAX_BODY_SVG),
            max_body_pdf: clamp("max_body_mb.pdf", self.max_body_pdf, 1, HARD_MAX_BODY_PDF),
            max_body_image: clamp(
                "max_body_mb.image",
                self.max_body_image,
                1,
                HARD_MAX_BODY_IMAGE,
            ),
            max_images: u32_of(clamp(
                "max_images",
                u64::from(self.max_images),
                0,
                u64::from(HARD_MAX_IMAGES),
            )),
            timeout: Duration::from_secs(secs),
            pdf_max_pages: u32_of(clamp(
                "pdf.max_pages",
                u64::from(self.pdf_max_pages),
                1,
                u64::from(HARD_MAX_PDF_PAGES),
            )),
            pdf_dpi: u32_of(clamp(
                "pdf.dpi",
                u64::from(self.pdf_dpi),
                u64::from(MIN_PDF_DPI),
                u64::from(HARD_MAX_PDF_DPI),
            )),
        };
        (limits, changed)
    }
}

/// `[render.chromium] viewport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Viewport {
    /// Pane width in cells × cell width in pixels.
    #[default]
    Auto,
    /// A fixed width in pixels (within [`VIEWPORT_PX`]).
    Px(u16),
}

/// Smallest and largest `[render.chromium] scale`.
pub const SCALE: std::ops::RangeInclusive<u8> = 1..=3;

/// `[render.chromium] scale`: device pixels per CSS pixel of a Chromium
/// screenshot (its device scale factor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Scale {
    /// From the terminal's cell height, so page text is about as tall as
    /// the terminal's own (`chromium::device_scale`); 1 where the picture
    /// is not shown pixel for pixel, as under a fixed viewport
    /// (`chromium::capture`).
    #[default]
    Auto,
    /// A fixed factor (within [`SCALE`]).
    Fixed(u8),
}

/// `[render.chromium] images` (design §4.7).
///
/// [`HistoryLiveInScope`](ImagePolicy::HistoryLiveInScope) is the
/// per-project opt-in (R10): it is **never** reachable from global config
/// (the loader refuses `history+live-in-scope` with a warning there) — only
/// a project's own `[settings.render.chromium] images` may select it, and
/// it is OFF by default. Choosing it is what changes the zero-egress
/// guarantee for that one project, so the engine attaches the scoped live
/// fetcher ([`HistoryImageSource`] with a client) only under this policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ImagePolicy {
    /// Every image request fails.
    None,
    /// Images are served from the project's history only.
    #[default]
    HistoryOnly,
    /// History first, then — on a miss — a scoped live fetch with hexe's
    /// own client (GET, no credentials, caps, redirects re-checked in scope
    /// per hop). Per-project opt-in only (R10); OFF by default.
    HistoryLiveInScope,
}

impl ImagePolicy {
    /// The `[render.chromium] images` config value.
    pub fn key(self) -> &'static str {
        match self {
            ImagePolicy::None => "none",
            ImagePolicy::HistoryOnly => "history-only",
            ImagePolicy::HistoryLiveInScope => "history+live-in-scope",
        }
    }

    /// True when hexe may fetch in-scope images live for this policy (the
    /// R10 opt-in). Only [`HistoryLiveInScope`](ImagePolicy::HistoryLiveInScope)
    /// returns true.
    pub fn allows_live(self) -> bool {
        matches!(self, ImagePolicy::HistoryLiveInScope)
    }

    /// True when the browser's image requests may be answered from a source
    /// (history, and live under the R10 opt-in); false means every image is
    /// refused.
    pub fn serves_images(self) -> bool {
        matches!(
            self,
            ImagePolicy::HistoryOnly | ImagePolicy::HistoryLiveInScope
        )
    }
}

/// `[render.chromium]` (used from R5). There is no sandbox, JavaScript or
/// network field on purpose: those are not configurable.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ChromiumSettings {
    /// Browser binary; empty searches `PATH`.
    pub binary: String,
    /// Screenshot width.
    pub viewport: Viewport,
    /// Device pixels per CSS pixel of the screenshot.
    pub scale: Scale,
    /// Image loading policy.
    pub images: ImagePolicy,
    /// Render also when the front end can only draw half blocks
    /// ([`RenderEnv::has_pixels`] is false): the page is then shown as a
    /// low-resolution half-block picture, which still shows its layout
    /// and colours (renderer audit D3). False keeps the renderer
    /// unavailable there ([`Why::NoGraphicsProtocol`]), so `auto` shows
    /// HTML text. The front end opts in: off in these defaults, on by
    /// default in the TUI's `[render] chromium_on_halfblocks`.
    pub on_halfblocks: bool,
}

/// Everything the render pipeline is configured with (`[render]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RenderSettings {
    /// Per-category renderer choices.
    pub renderer: Choices,
    /// Numeric caps (clamped to the hard maxima).
    pub limits: Limits,
    /// Byte budget of the render cache (at most [`HARD_MAX_CACHE`]).
    pub cache_bytes: u64,
    /// Chromium options.
    pub chromium: ChromiumSettings,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            renderer: Choices::default(),
            limits: Limits::default(),
            cache_bytes: 128 * MIB,
            chromium: ChromiumSettings::default(),
        }
    }
}

impl RenderSettings {
    /// These settings with the hard maxima enforced (limits, cache budget,
    /// viewport). The service applies this to whatever it is given.
    pub fn sanitized(mut self) -> Self {
        self.limits = self.limits.clamped().0;
        if let Scale::Fixed(n) = self.chromium.scale {
            self.chromium.scale = Scale::Fixed(n.clamp(*SCALE.start(), *SCALE.end()));
        }
        self.cache_bytes = self.cache_bytes.min(HARD_MAX_CACHE);
        if let Viewport::Px(px) = self.chromium.viewport {
            self.chromium.viewport =
                Viewport::Px(px.clamp(*VIEWPORT_PX.start(), *VIEWPORT_PX.end()));
        }
        self
    }
}

/// What a renderer is given: the decoded body and what is known about it.
#[derive(Debug, Clone)]
pub struct RenderInput {
    /// The decoded body (R1), at most the decode budget.
    pub body: Arc<[u8]>,
    /// Its category ([`classify`]).
    pub category: Category,
    /// The response's `Content-Type` (a hint only), sanitised.
    pub content_type: Option<String>,
    /// False if decoding stopped early (cap, corrupt stream, unknown
    /// coding): `body` is a prefix or still encoded.
    pub complete: bool,
    /// The `charset` parameter of `Content-Type`, lowercased, unquoted,
    /// at most [`charset::MAX_LABEL`] bytes (a hint for text renderers).
    pub charset: Option<String>,
    /// Width in cells reflowing renderers lay text out for (within
    /// [`TEXT_WIDTH`]; 0: [`DEFAULT_TEXT_WIDTH`]).
    pub width: u16,
    /// The absolute `http(s)` URL the response answered, when known and
    /// well formed ([`clean_document_url`]): page renderers resolve the
    /// document's relative URLs against it. Never fetched.
    pub url: Option<String>,
}

/// Longest document URL a renderer is given, bytes.
pub const MAX_DOCUMENT_URL: usize = 4096;

/// The URL of the document a response is, from where its request went:
/// `scheme://host[:port]` of `target` plus the request-target `path`
/// (origin-form, or absolute-form, whose path and query are kept). `None`
/// when `path` is neither (`*`, an authority) or the result is not a clean
/// URL ([`clean_document_url`]).
pub fn document_url(target: &crate::net::Target, path: &str) -> Option<String> {
    let path = if path.starts_with('/') {
        path
    } else {
        // Absolute-form: keep what follows the authority.
        let rest = path.split_once("://")?.1;
        rest.find(['/', '?']).and_then(|i| rest.get(i..))?
    };
    let slash = if path.starts_with('/') { "" } else { "/" };
    clean_document_url(&format!("{target}{slash}{path}"))
}

/// [`document_url`] for the response to `request` as sent to `target`.
pub fn document_url_of(
    target: &crate::net::Target,
    request: &crate::http::HttpMessage,
) -> Option<String> {
    let line = request.request_line()?;
    document_url(
        target,
        std::str::from_utf8(request.span_bytes(line.target?)).ok()?,
    )
}

/// `url` as a renderer may use it for a document's base: an absolute
/// `http(s)` URL without its fragment. `None` for another scheme, user
/// info, control or hidden characters, whitespace, an authority a parser
/// could read two ways, or more than [`MAX_DOCUMENT_URL`] bytes.
pub fn clean_document_url(url: &str) -> Option<String> {
    let url = url.split_once('#').map_or(url, |(u, _)| u);
    if url.len() > MAX_DOCUMENT_URL
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || crate::http::display::is_hidden_char(c))
    {
        return None;
    }
    let parts = crate::scope::UrlParts::parse(url)?;
    let authority = url.split_once("://")?.1;
    let authority = authority
        .find(['/', '?'])
        .map_or(authority, |i| authority.get(..i).unwrap_or(authority));
    if parts.host.is_empty() || authority.contains('@') {
        return None;
    }
    Some(url.to_owned())
}

impl RenderInput {
    /// The layout width, cells: [`RenderInput::width`] clamped into
    /// [`TEXT_WIDTH`], [`DEFAULT_TEXT_WIDTH`] for 0.
    pub fn text_width(&self) -> u16 {
        text_width(self.width)
    }
}

/// A requested layout width, cells, clamped into [`TEXT_WIDTH`];
/// [`DEFAULT_TEXT_WIDTH`] for 0.
pub fn text_width(width: u16) -> u16 {
    if width == 0 {
        DEFAULT_TEXT_WIDTH
    } else {
        width.clamp(*TEXT_WIDTH.start(), *TEXT_WIDTH.end())
    }
}

/// One rasterised page (or the whole of an image).
#[derive(Clone, PartialEq, Eq)]
pub struct PixelPage {
    /// Unique in this process ([`image::next_pixel_id`]): front ends key
    /// their scaled and encoded copies by it.
    pub id: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width × height` RGBA pixels (not premultiplied), row-major.
    pub rgba: Vec<u8>,
    /// What it was decoded from (`PNG`, `SVG`).
    pub format: &'static str,
    /// The source's own size in pixels (an image larger than
    /// [`image::MAX_OUTPUT_SIDE`] is kept scaled down; an SVG's intrinsic
    /// size).
    pub source: (u32, u32),
    /// An SVG with text this build does not draw (no fonts): the front
    /// end says so and points at the source view.
    pub text_not_drawn: bool,
    /// A page screenshot (`html.chromium`): drawn at the pane's width and
    /// scrolled, not fitted; `None` for pictures.
    pub page: Option<PageInfo>,
}

/// What a page screenshot ([`PixelPage::page`]) says about its render.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PageInfo {
    /// Requests the page made that were refused (everything but images
    /// served by hexe).
    pub blocked: u32,
    /// Images served from the project's history (R6).
    pub images_history: u32,
    /// Images fetched live in scope (R6).
    pub images_live: u32,
    /// The page's laid-out height, in the picture's pixels (more than
    /// [`PixelPage::height`] when the screenshot was cut).
    pub full_height: u32,
    /// The page's laid-out width, in the picture's pixels (run 5, R5-1:
    /// more than [`PixelPage::width`], the captured width, when a page
    /// wider than the viewport was cut at the capture's width cap; 0:
    /// not known, as wide as the picture).
    pub full_width: u32,
    /// The layout viewport's width, in the picture's pixels: the width
    /// the page was laid out for and the front end draws at the pane's
    /// width. Less than [`PixelPage::width`] when the page is wider than
    /// the viewport and was captured beyond it (R5-1); 0: not known, the
    /// picture's width.
    pub view_width: u32,
    /// The picture's pixels per CSS pixel of the page (`[render.chromium]
    /// scale`; 0 and 1 both mean one). The picture's sizes, `full_height`
    /// too, are device pixels; a length of the page is that divided by
    /// this ([`PageInfo::css_px`]).
    pub scale: u32,
    /// Set only for a PDF render (`pdf.hayro`, R7): how many of the
    /// document's pages were drawn and whether the worker was network
    /// isolated. `None` for a Chromium screenshot.
    pub pdf: Option<PdfInfo>,
}

impl PageInfo {
    /// `px` of the picture (device pixels) as CSS pixels of the page,
    /// rounded to the nearest.
    pub fn css_px(&self, px: u32) -> u32 {
        let scale = self.scale.max(1);
        px.saturating_add(scale / 2) / scale
    }

    /// The layout viewport's width for a picture `width` pixels wide
    /// ([`Self::view_width`], or `width` when not known or wider).
    pub fn view_px(&self, width: u32) -> u32 {
        match self.view_width {
            0 => width,
            v => v.min(width),
        }
    }

    /// The page's width when a picture `width` pixels wide was cut short
    /// of it (R5-1); `None` when the whole width was captured.
    pub fn width_cut(&self, width: u32) -> Option<u32> {
        (self.full_width > width).then_some(self.full_width)
    }
}

/// What a PDF render ([`PageInfo::pdf`], R7) says about itself: the page
/// count it covers and whether it ran in a network namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PdfInfo {
    /// Pages drawn into the composite.
    pub pages_rendered: u32,
    /// Pages the document has (more than `pages_rendered` when capped by
    /// `[render.pdf] max_pages` or the pixel budget).
    pub pages_total: u32,
    /// The `[render.pdf] max_pages` cap in force.
    pub max_pages: u32,
    /// True when the worker ran in a network namespace (`bwrap`/`unshare`);
    /// false means resource-limited only, so the Render view warns.
    pub sandboxed: bool,
}

impl PdfInfo {
    /// True when the document had more pages than were drawn.
    pub fn pages_capped(&self) -> bool {
        self.pages_rendered < self.pages_total
    }
}

impl fmt::Debug for PixelPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PixelPage")
            .field("id", &self.id)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgba.len())
            .field("format", &self.format)
            .field("source", &self.source)
            .field("text_not_drawn", &self.text_not_drawn)
            .field("page", &self.page)
            .finish()
    }
}

/// How a span of rendered text is meant to look; the TUI maps each to a
/// theme colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextStyle {
    /// Body text.
    Plain,
    /// Secondary text (offsets, ASCII column, notes).
    Muted,
    /// An escape standing for bytes that are not shown raw (`\x1b`).
    Escape,
    /// Emphasis (headings, tags).
    Accent,
    /// A warning about the response (render notices).
    Warn,
    /// A link's text or target (HTML text; links are shown, never
    /// followed).
    Link,
    /// Strong text (`<strong>`, `<b>`, headings).
    Strong,
    /// Emphasised text (`<em>`, `<i>`).
    Emphasis,
    /// Code and preformatted text.
    Code,
    /// A form row or control label written in by HTML text (`form POST
    /// /x`, `[hidden: csrf=…]`).
    Form,
    /// Source highlighting with the editor's markup token classes (C3).
    Markup(crate::http::body::BodyTokenKind),
}

/// A run of text in one style. The text never holds control, bidi or
/// zero-width characters ([`crate::http::display::is_hidden_char`]): those
/// arrive as visible escapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSpan {
    /// The text (safe to draw).
    pub text: String,
    /// Its look.
    pub style: TextStyle,
}

/// One line of styled text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextLine {
    /// Its spans, left to right.
    pub spans: Vec<TextSpan>,
}

impl TextLine {
    /// Appends `text` in `style`, merging with the previous span when the
    /// style is the same.
    pub fn push(&mut self, text: &str, style: TextStyle) {
        match self.spans.last_mut() {
            Some(last) if last.style == style => last.text.push_str(text),
            _ => self.spans.push(TextSpan {
                text: text.to_owned(),
                style,
            }),
        }
    }

    /// Bytes of text held.
    pub fn len(&self) -> usize {
        self.spans.iter().map(|s| s.text.len()).sum()
    }

    /// True if the line has no text.
    pub fn is_empty(&self) -> bool {
        self.spans.iter().all(|s| s.text.is_empty())
    }

    /// Drops spare capacity (a finished line is kept, possibly cached).
    pub fn shrink_to_fit(&mut self) {
        for s in &mut self.spans {
            s.text.shrink_to_fit();
        }
        self.spans.shrink_to_fit();
    }
}

/// Text output: lines of styled spans.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StyledText {
    /// The lines.
    pub lines: Vec<TextLine>,
    /// What part is shown when the output is cut (`256 KiB of 1.2 MiB`),
    /// for the header row's `truncated · …` hint; `None` when whole.
    pub cut: Option<String>,
    /// Fixed-width rows that must stay on one screen row (a hex dump): the
    /// front end clips them to the pane, never wrapping a row mid-way
    /// (QA-141). Notices above the body still wrap.
    pub tabular: bool,
}

/// `n` bytes for people: `812 B`, `256 KiB`, `1.2 MiB`.
pub fn human_size(n: usize) -> String {
    const KIB: usize = 1024;
    if n < KIB {
        format!("{n} B")
    } else if n < KIB * KIB {
        format!("{} KiB", n / KIB)
    } else {
        let tenths = n.saturating_mul(10) / (KIB * KIB);
        format!("{}.{} MiB", tenths / 10, tenths % 10)
    }
}

/// What a renderer produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderOutput {
    /// Pixels, drawn with the terminal's graphics protocol or half blocks.
    Pixels(PixelPage),
    /// Styled text, drawn as a paragraph.
    Text(StyledText),
}

impl RenderOutput {
    /// Approximate heap bytes held (the cache's accounting unit): what is
    /// allocated (capacities, not lengths) plus [`ALLOC_OVERHEAD`] per
    /// allocation, so many tiny lines are not counted as nearly free.
    pub fn cost(&self) -> usize {
        match self {
            RenderOutput::Pixels(p) => p.rgba.capacity() + ALLOC_OVERHEAD + 64,
            RenderOutput::Text(t) => {
                let lines: usize = t
                    .lines
                    .iter()
                    .map(|l| {
                        let spans: usize = l
                            .spans
                            .iter()
                            .map(|s| s.text.capacity() + ALLOC_OVERHEAD)
                            .sum();
                        l.spans.capacity() * std::mem::size_of::<TextSpan>()
                            + ALLOC_OVERHEAD
                            + spans
                    })
                    .sum();
                t.lines.capacity() * std::mem::size_of::<TextLine>() + ALLOC_OVERHEAD + lines
            }
        }
    }
}

/// Why a render failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RenderError {
    /// The body is over this category's cap.
    #[error("{category} body is over the {limit}-byte render limit")]
    TooLarge {
        /// The category.
        category: Category,
        /// The cap, bytes.
        limit: u64,
    },
    /// The renderer did not finish in time.
    #[error("render timed out after {} s", .0.as_secs())]
    TimedOut(Duration),
    /// The render was cancelled (superseded or shut down).
    #[error("render cancelled")]
    Cancelled,
    /// The renderer cannot run here.
    #[error("renderer unavailable: {0}")]
    Unavailable(Why),
    /// The renderer failed on this input.
    #[error("{0}")]
    Failed(String),
}

/// The future a renderer returns.
pub type RenderFuture = Pin<Box<dyn Future<Output = Result<RenderOutput, RenderError>> + Send>>;

/// One render backend. Implementations must treat the input as hostile:
/// bounded work, no network, no files, no panics; they should stop soon
/// after `cancel` fires (the service also drops them at the timeout).
pub trait Renderer: Send + Sync + fmt::Debug {
    /// Stable id, used in `[render.renderer]` (`body`, `html.text`).
    fn id(&self) -> &'static str;
    /// Display name (`Decoded body`).
    fn name(&self) -> &'static str;
    /// The categories it renders.
    fn categories(&self) -> &'static [Category];
    /// True for a renderer whose picture wants a pixel protocol (a page
    /// screenshot, PDF pages). It still runs with half blocks, where the
    /// quick switch offers it and an explicit `[render.renderer]` choice
    /// gets it (CQ-13), but `auto` then prefers the next renderer that does
    /// not: text reads better than a page in half blocks.
    fn needs_graphics(&self) -> bool;
    /// Whether it can run in `env` (cheap; called per request).
    fn availability(&self, env: &RenderEnv) -> Availability;
    /// True if its output depends on [`RenderInput::width`] (laid out for
    /// the pane): the front end renders again when the pane is resized.
    fn reflows(&self) -> bool {
        false
    }
    /// Takes new settings and environment (the service calls it whenever
    /// they change; clamped already). Renderers that keep state (a
    /// browser) restart it when their part changed.
    fn configure(&self, _settings: &RenderSettings, _env: &RenderEnv) {}
    /// Attaches the [`ImageSource`] that resolves paused image requests
    /// (R6; Chromium only). The default ignores it.
    fn set_image_source(&self, _source: std::sync::Arc<dyn ImageSource>) {}
    /// Renders `input` within `limits`.
    fn render(
        &self,
        input: RenderInput,
        limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture;
}

#[cfg(test)]
mod tests;
