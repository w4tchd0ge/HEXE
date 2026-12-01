//! The `svg` renderer (R3): SVG rasterised with `resvg`, and `svg.source`,
//! the SVG's text (the decoded-body view under its own name).
//!
//! # Hostile SVG
//!
//! - **No network, no files.** `<image href>` goes through our own
//!   resolver: anything but a `data:` URL is refused (no `file:`, no
//!   relative path, no `http:`), `resources_dir` is unset, and only
//!   PNG/JPEG/GIF/WebP data within the image caps is accepted (nested SVG
//!   is refused, so there is no recursion).
//! - **No fonts.** usvg is built without its `text` feature: there is no
//!   font database, so no system font is ever read; `<text>` is skipped.
//! - **No bombs.** [`guard`] pre-parses with `roxmltree` under a node cap
//!   ([`MAX_SVG_NODES`]), refuses entity declarations (the only XML
//!   expansion), caps nesting ([`MAX_SVG_DEPTH`]) and estimates how many
//!   nodes `<use>` references expand to, refusing past the cap. The raster
//!   is at most [`SVG_RASTER_SIDE`] a side.
//!
//! When rasterising fails the service falls back (for `auto`) to
//! `svg.source` with a note.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use resvg::tiny_skia;
use tokio_util::sync::CancellationToken;

use super::image::{check_size, format_of, next_pixel_id, probe};
use super::text::text_view;
use super::{
    Availability, Category, Limits, PixelPage, RenderEnv, RenderError, RenderFuture, RenderInput,
    RenderOutput, Renderer,
};

/// Id of the SVG rasteriser.
pub const SVG_ID: &str = "svg";

/// Id of the SVG source view.
pub const SVG_SOURCE_ID: &str = "svg.source";

/// Largest SVG rasterised, bytes.
pub const MAX_SVG_INPUT: usize = 8 * 1024 * 1024;

/// Most XML nodes (elements, text, comments) an SVG may have, counting
/// what `<use>` expands to.
pub const MAX_SVG_NODES: usize = 50_000;

/// Deepest element nesting accepted.
pub const MAX_SVG_DEPTH: usize = 128;

/// Longest side of the rasterised SVG, pixels (it is scaled to fit this
/// box, up or down: vectors scale cleanly).
pub const SVG_RASTER_SIDE: u32 = 1024;

/// Most pixels of one embedded `data:` image.
pub const MAX_EMBEDDED_PIXELS: u64 = 4 * 1024 * 1024;

/// Largest own-size reported in the footer (QA-162). An SVG may declare an
/// absurd intrinsic size (`width="1e9"`, `width="100000"`); the raster is
/// already fitted to [`SVG_RASTER_SIDE`], so a billion-pixel footer number
/// is only noise — the reported size is clamped to the image render limit.
pub const MAX_REPORTED_SIDE: u32 = super::image::MAX_DIMENSION;

/// Why an SVG was not rasterised (one line, safe to show).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SvgError {
    /// Over [`MAX_SVG_INPUT`].
    #[error("SVG is over the {} MiB rasterise limit", MAX_SVG_INPUT / (1024 * 1024))]
    TooLarge,
    /// Not well-formed XML (or over the node cap while parsing).
    #[error("SVG does not parse: {0}")]
    Parse(String),
    /// Declares XML entities.
    #[error("SVG declares XML entities; not rasterised")]
    Entities,
    /// Over [`MAX_SVG_NODES`], counting `<use>` expansion.
    #[error("SVG has over {MAX_SVG_NODES} nodes (with <use> expanded)")]
    TooManyNodes,
    /// Nested deeper than [`MAX_SVG_DEPTH`].
    #[error("SVG nests deeper than {MAX_SVG_DEPTH} elements")]
    TooDeep,
    /// No usable size.
    #[error("SVG has no usable size")]
    NoSize,
    /// Drawing it would cost more CPU than [`super::svg_budget::MAX_SVG_WORK`]
    /// (huge filter kernels, many filtered layers, dash or pattern bombs).
    #[error("SVG is too costly to draw (filters, patterns or layers over the render limit)")]
    TooCostly,
    /// Drawing it would hold more than
    /// [`super::svg_budget::MAX_SVG_LIVE_BYTES`] of layers at once.
    #[error("SVG needs more memory to draw than the render limit")]
    OverMemory,
    /// The rasteriser panicked on it (contained; reported upstream-worthy).
    #[error("SVG rasteriser failed on this document: {0}")]
    Crashed(String),
}

/// True if the document has a `text`, `tspan` or `textPath` element with
/// non-whitespace content (this build draws no text: no fonts).
pub fn has_text(doc: &roxmltree::Document<'_>) -> bool {
    doc.descendants().any(|n| {
        n.is_element()
            && matches!(n.tag_name().name(), "text" | "tspan" | "textPath")
            && n.descendants()
                .any(|t| t.is_text() && t.text().is_some_and(|s| !s.trim().is_empty()))
    })
}

/// Checks `text` against the caps and parses it; the parsed document is
/// what usvg converts.
pub fn guard(text: &str) -> Result<roxmltree::Document<'_>, SvgError> {
    if text.len() > MAX_SVG_INPUT {
        return Err(SvgError::TooLarge);
    }
    if contains_ci(text.as_bytes(), b"<!entity") {
        return Err(SvgError::Entities);
    }
    let opts = roxmltree::ParsingOptions {
        // A doctype without entities is common (Illustrator exports);
        // entities were refused above.
        allow_dtd: true,
        nodes_limit: u32::try_from(MAX_SVG_NODES).unwrap_or(u32::MAX),
        // No external entity is ever resolved (the default resolves none).
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, opts).map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => SvgError::TooManyNodes,
        other => SvgError::Parse(clip(&other.to_string())),
    })?;
    let mut ids = HashMap::new();
    for n in doc.descendants() {
        if let Some(id) = n.attribute("id") {
            ids.entry(id).or_insert(n);
        }
    }
    // Depth, iteratively.
    let mut stack = vec![(doc.root(), 0usize)];
    while let Some((n, d)) = stack.pop() {
        if d > MAX_SVG_DEPTH {
            return Err(SvgError::TooDeep);
        }
        for c in n.children() {
            stack.push((c, d + 1));
        }
    }
    // `url(#id)` in style sheets applies to whichever elements match: count
    // it as referenced by every element (conservative).
    let mut css = Vec::new();
    for n in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "style")
    {
        for t in n.descendants().filter_map(|t| t.text()) {
            css.extend(url_ids(t));
        }
    }
    css.sort_unstable();
    css.dedup();
    let cx = Refs { ids, css };
    let mut memo = HashMap::new();
    let total = expanded(doc.root(), &cx, &mut memo, &mut Vec::new(), 0);
    if total > MAX_SVG_NODES as u64 {
        return Err(SvgError::TooManyNodes);
    }
    Ok(doc)
}

/// What [`expanded`] follows: elements by id, and the ids style sheets
/// reference.
struct Refs<'a, 'i> {
    ids: HashMap<&'a str, roxmltree::Node<'a, 'i>>,
    css: Vec<&'a str>,
}

/// The `id`s of every `url(#id)` in `s` (quotes allowed).
fn url_ids(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(at) = rest.find("url(") {
        rest = &rest[at + 4..];
        let inner = rest.split(')').next().unwrap_or_default();
        let id = inner
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .trim()
            .strip_prefix('#');
        if let Some(id) = id.filter(|i| !i.is_empty()) {
            out.push(id);
        }
    }
    out
}

/// The ids element `n` references: `href` / `xlink:href` (`<use>`,
/// pattern and gradient inheritance, `<feImage>`, `<textPath>`) and every
/// `url(#id)` in an attribute (`fill`, `stroke`, `filter`, `mask`,
/// `clip-path`, `marker-*`, `style`).
fn element_refs<'a>(n: roxmltree::Node<'a, '_>) -> Vec<&'a str> {
    let mut out = Vec::new();
    for a in n.attributes() {
        let v = a.value();
        if a.name() == "href" {
            if let Some(id) = v.trim().strip_prefix('#') {
                out.push(id);
            }
        } else if v.contains("url(") {
            out.extend(url_ids(v));
        }
    }
    out
}

/// Nodes under `n` once every reference (`<use>`, paint servers, filters,
/// masks, clip paths, markers, `href` inheritance) is replaced by what it
/// references, as usvg's conversion and resvg's drawing walk them
/// (saturating; a reference cycle counts nothing, as usvg drops it).
/// QA R3: a chain of patterns each filling 8 shapes with the previous one
/// is 8^11 subtree walks inside usvg itself, before any budget can run.
fn expanded<'a, 'i>(
    n: roxmltree::Node<'a, 'i>,
    cx: &Refs<'a, 'i>,
    memo: &mut HashMap<roxmltree::NodeId, u64>,
    path: &mut Vec<roxmltree::NodeId>,
    depth: usize,
) -> u64 {
    const OVER: u64 = MAX_SVG_NODES as u64 + 1;
    if let Some(&v) = memo.get(&n.id()) {
        return v;
    }
    if path.contains(&n.id()) {
        return 0;
    }
    // A `<use>` chain is a path through the document; the depth check
    // keeps this recursion bounded (nesting is capped separately).
    if depth > MAX_SVG_DEPTH * 4 {
        return OVER;
    }
    path.push(n.id());
    let mut total = 1u64;
    for c in n.children() {
        total = total.saturating_add(expanded(c, cx, memo, path, depth + 1));
        if total > OVER {
            break;
        }
    }
    if n.is_element() {
        let refs = element_refs(n);
        for id in refs.iter().chain(cx.css.iter()) {
            if total > OVER {
                break;
            }
            if let Some(target) = cx.ids.get(id) {
                total = total.saturating_add(expanded(*target, cx, memo, path, depth + 1));
            }
        }
    }
    path.pop();
    let total = total.min(OVER);
    memo.insert(n.id(), total);
    total
}

fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn clip(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// usvg options: no resources directory, our href resolver.
fn options() -> resvg::usvg::Options<'static> {
    use resvg::usvg::{ImageHrefResolver, ImageKind, Options};
    let resolver = ImageHrefResolver {
        resolve_data: Box::new(|_mime: &str, data: Arc<Vec<u8>>, _: &Options| {
            // Sniff, never trust the declared MIME type; nested SVG is
            // refused (no recursion), as is anything over the caps.
            let (format, _) = format_of(&data)?;
            let (w, h) = probe(&data, format).ok()?;
            if u64::from(w) * u64::from(h) > MAX_EMBEDDED_PIXELS {
                return None;
            }
            match format {
                image::ImageFormat::Png => Some(ImageKind::PNG(data)),
                image::ImageFormat::Jpeg => Some(ImageKind::JPEG(data)),
                image::ImageFormat::Gif => Some(ImageKind::GIF(data)),
                image::ImageFormat::WebP => Some(ImageKind::WEBP(data)),
                _ => None,
            }
        }),
        // Paths and URLs: never loaded.
        resolve_string: Box::new(|_href: &str, _: &Options| None),
    };
    Options {
        resources_dir: None,
        image_href_resolver: resolver,
        ..Options::default()
    }
}

/// Rasterises `bytes` (blocking; bounded by the caps).
pub fn rasterise(bytes: &[u8]) -> Result<PixelPage, SvgError> {
    if bytes.len() > MAX_SVG_INPUT {
        return Err(SvgError::TooLarge);
    }
    let text = decode_svg_text(bytes)?;
    let doc = guard(&text)?;
    // usvg / resvg / tiny-skia have panicked on crafted input (an
    // `unwrap` in tiny-skia's anti-aliased scan, overflow in the box
    // blur): contain it to this render (`crate::contain`).
    crate::contain::contained(|| rasterise_doc(&doc))
        .unwrap_or_else(|e| Err(SvgError::Crashed(clip(&e))))
}

/// Decodes `bytes` to the SVG source: UTF-8 (byte-order mark stripped), or
/// UTF-16 when it carries a UTF-16 byte-order mark (Illustrator and old
/// Inkscape can emit UTF-16; QA-160). Other encodings are refused as not
/// UTF-8. No entity is resolved here — [`guard`] still refuses declarations.
fn decode_svg_text(bytes: &[u8]) -> Result<Cow<'_, str>, SvgError> {
    let stripped = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(stripped) {
        return Ok(Cow::Borrowed(s));
    }
    if let Some((enc, _)) = encoding_rs::Encoding::for_bom(bytes) {
        if enc == encoding_rs::UTF_16LE || enc == encoding_rs::UTF_16BE {
            // `decode` removes the byte-order mark itself.
            return Ok(Cow::Owned(enc.decode(bytes).0.into_owned()));
        }
    }
    Err(SvgError::Parse("not UTF-8".into()))
}

/// [`rasterise`] after the guard.
fn rasterise_doc(doc: &roxmltree::Document<'_>) -> Result<PixelPage, SvgError> {
    let tree = resvg::usvg::Tree::from_xmltree(doc, &options())
        .map_err(|e| SvgError::Parse(clip(&e.to_string())))?;
    let size = tree.size();
    let (sw, sh) = (size.width(), size.height());
    if !(sw.is_finite() && sh.is_finite() && sw > 0.0 && sh > 0.0) {
        return Err(SvgError::NoSize);
    }
    let side = SVG_RASTER_SIDE as f32;
    let scale = (side / sw).min(side / sh);
    let px = |v: f32| ((v * scale).round() as u32).clamp(1, SVG_RASTER_SIDE);
    let (w, h) = (px(sw), px(sh));
    check_size(w, h).map_err(|_| SvgError::NoSize)?;
    let root = tiny_skia::Transform::from_scale(scale, scale);
    // resvg has no limits of its own: bound CPU and memory first.
    super::svg_budget::check(&tree, root, w, h).map_err(|o| match o {
        super::svg_budget::Over::Work => SvgError::TooCostly,
        super::svg_budget::Over::Memory => SvgError::OverMemory,
    })?;
    let text_not_drawn = has_text(doc);
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or(SvgError::NoSize)?;
    resvg::render(&tree, root, &mut pixmap.as_mut());
    let mut rgba = Vec::with_capacity(pixmap.pixels().len() * 4);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    // QA-162: an absurd declared size is clamped for the footer; the raster
    // above is already fitted to the caps.
    let round = |v: f32| (v.round() as u32).clamp(1, MAX_REPORTED_SIDE);
    Ok(PixelPage {
        id: next_pixel_id(),
        width: w,
        height: h,
        rgba,
        format: "SVG",
        source: (round(sw), round(sh)),
        text_not_drawn,
        page: None,
    })
}

/// Rasterises SVG. See the [module docs](self).
#[derive(Debug, Clone, Copy, Default)]
pub struct SvgRenderer;

impl Renderer for SvgRenderer {
    fn id(&self) -> &'static str {
        SVG_ID
    }

    fn name(&self) -> &'static str {
        "SVG"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Svg]
    }

    fn needs_graphics(&self) -> bool {
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Available
    }

    fn render(
        &self,
        input: RenderInput,
        _limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        Box::pin(async move {
            let job = tokio::task::spawn_blocking(move || {
                if cancel.is_cancelled() {
                    return Err(RenderError::Cancelled);
                }
                rasterise(&input.body).map_err(|e| RenderError::Failed(e.to_string()))
            });
            match job.await {
                Ok(r) => r.map(RenderOutput::Pixels),
                Err(e) => Err(RenderError::Failed(format!("SVG render failed: {e}"))),
            }
        })
    }
}

/// The SVG's text, highlighted like the decoded body.
#[derive(Debug, Clone, Copy, Default)]
pub struct SvgSourceRenderer;

impl Renderer for SvgSourceRenderer {
    fn id(&self) -> &'static str {
        SVG_SOURCE_ID
    }

    fn name(&self) -> &'static str {
        "SVG source"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Svg]
    }

    fn needs_graphics(&self) -> bool {
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Available
    }

    fn render(
        &self,
        input: RenderInput,
        _limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        Box::pin(async move {
            let job = tokio::task::spawn_blocking(move || text_view(&input.body, &cancel));
            match job.await {
                Ok(Some(text)) => Ok(RenderOutput::Text(text)),
                Ok(None) => Err(RenderError::Cancelled),
                Err(e) => Err(RenderError::Failed(format!("text view failed: {e}"))),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="#ff0000"/></svg>"##;

    #[test]
    fn rasterises_to_the_fit_box() {
        let p = rasterise(SQUARE.as_bytes()).unwrap();
        assert_eq!((p.width, p.height), (512, 1024));
        assert_eq!(p.source, (10, 20));
        assert_eq!(p.format, "SVG");
        assert_eq!(&p.rgba[..4], &[255, 0, 0, 255]);
        assert_eq!(p.rgba.len(), 512 * 1024 * 4);
    }

    /// QA-160: a UTF-16 (byte-order mark) SVG rasterises like its UTF-8
    /// twin; the entity guard still runs on the decoded text.
    #[test]
    fn utf16_svg_rasterises_and_keeps_the_entity_guard() {
        let utf16 = |s: &str, le: bool| {
            let mut v = if le {
                vec![0xffu8, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            for u in s.encode_utf16() {
                v.extend(if le { u.to_le_bytes() } else { u.to_be_bytes() });
            }
            v
        };
        for le in [true, false] {
            let p = rasterise(&utf16(SQUARE, le)).unwrap();
            assert_eq!((p.width, p.height), (512, 1024));
            assert_eq!(&p.rgba[..4], &[255, 0, 0, 255]);
        }
        // A UTF-16 billion-laughs is still refused for its entities.
        let bomb = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aa"><!ENTITY b "&a;&a;">]><svg xmlns="http://www.w3.org/2000/svg"><text>&b;</text></svg>"#;
        assert_eq!(
            rasterise(&utf16(bomb, true)).unwrap_err(),
            SvgError::Entities
        );
    }

    /// QA-162: an absurd declared size is clamped in the reported own-size
    /// (the raster itself is already fitted).
    #[test]
    fn huge_declared_size_is_clamped_in_the_footer() {
        for s in [
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1e9" height="1e9" viewBox="0 0 200 100"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="100000"/>"#,
        ] {
            let p = rasterise(s.as_bytes()).unwrap();
            assert!(
                p.source.0 <= MAX_REPORTED_SIDE && p.source.1 <= MAX_REPORTED_SIDE,
                "{:?} reported {:?}",
                s,
                p.source
            );
            assert!(p.width <= SVG_RASTER_SIDE && p.height <= SVG_RASTER_SIDE);
        }
    }

    #[test]
    fn external_hrefs_are_never_loaded() {
        // A file that exists: still not read.
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("x.png");
        let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 255]));
        img.save(&png).unwrap();
        for href in [
            format!("file://{}", png.display()),
            png.display().to_string(),
            "x.png".into(),
            "http://127.0.0.1:9/pixel.png".into(),
            "https://example.invalid/a.svg#b".into(),
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><image width="4" height="4" href="{href}"/><image width="4" height="4" xlink:href="{href}"/></svg>"#
            );
            let p = rasterise(svg.as_bytes()).unwrap();
            assert!(p.rgba.chunks(4).all(|c| c[3] == 0), "{href}: nothing drawn");
        }
    }

    #[test]
    fn data_images_within_the_caps_are_drawn_and_nested_svg_is_not() {
        use base64::Engine as _;
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 255, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        // Declared as SVG: sniffed, so still the PNG.
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><image width="4" height="4" href="data:image/svg+xml;base64,{b64}"/></svg>"#
        );
        let p = rasterise(svg.as_bytes()).unwrap();
        assert!(p.rgba.chunks(4).any(|c| c == [0, 0, 255, 255]));
        let inner = base64::engine::general_purpose::STANDARD.encode(SQUARE);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><image width="4" height="4" href="data:image/svg+xml;base64,{inner}"/></svg>"#
        );
        let p = rasterise(svg.as_bytes()).unwrap();
        assert!(p.rgba.chunks(4).all(|c| c[3] == 0), "nested SVG refused");
    }

    #[test]
    fn node_bombs_are_refused() {
        // Flat: many nodes.
        let mut s = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
        for _ in 0..MAX_SVG_NODES {
            s.push_str("<g/>");
        }
        s.push_str("</svg>");
        assert_eq!(rasterise(s.as_bytes()).unwrap_err(), SvgError::TooManyNodes);
        // `<use>` fan-out: 10 levels of 10 copies is 10^10 nodes.
        let mut s = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><defs><rect id="l0" width="1" height="1"/>"#,
        );
        for l in 1..=10 {
            s.push_str(&format!(r#"<g id="l{l}">"#));
            for _ in 0..10 {
                s.push_str(&format!(r##"<use xlink:href="#l{}"/>"##, l - 1));
            }
            s.push_str("</g>");
        }
        s.push_str(r##"</defs><use href="#l10"/></svg>"##);
        assert_eq!(rasterise(s.as_bytes()).unwrap_err(), SvgError::TooManyNodes);
        // Deep nesting.
        let s = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg">{}{}</svg>"#,
            "<g>".repeat(MAX_SVG_DEPTH + 5),
            "</g>".repeat(MAX_SVG_DEPTH + 5)
        );
        assert_eq!(rasterise(s.as_bytes()).unwrap_err(), SvgError::TooDeep);
        // Entities (billion laughs).
        let s = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><svg xmlns="http://www.w3.org/2000/svg"><text>&b;</text></svg>"#;
        assert_eq!(rasterise(s.as_bytes()).unwrap_err(), SvgError::Entities);
        // A self-referencing `<use>` cycle is not a bomb.
        let s = r##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><g id="a"><use href="#a"/></g></svg>"##;
        assert!(rasterise(s.as_bytes()).is_ok());
    }

    #[test]
    fn text_without_fonts_and_odd_sizes_do_not_panic() {
        let s = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="10"><text x="0" y="10" font-family="serif">hello</text></svg>"#;
        let p = rasterise(s.as_bytes()).unwrap();
        assert!(p.rgba.chunks(4).all(|c| c[3] == 0), "no fonts: no glyphs");
        for s in [
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="10"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1e30" height="1"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 -5 5"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="NaN" height="Infinity"/>"#,
            "<svg",
            "",
            "<html/>",
        ] {
            let _ = rasterise(s.as_bytes());
        }
        assert!(rasterise(&[0xff, 0xfe, 0x3c]).is_err());
    }

    const NS: &str =
        r#"xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink""#;

    /// Rasterises with a deadline: a bomb that got through would hang the
    /// test instead of failing it.
    fn rasterise_quickly(s: &str) -> Result<PixelPage, SvgError> {
        let t = std::time::Instant::now();
        let r = rasterise(s.as_bytes());
        assert!(
            t.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            t.elapsed()
        );
        r
    }

    /// QA R3: filter CPU bombs (resvg has no limits): huge morphology
    /// radii, a giant convolution kernel, a billion turbulence octaves,
    /// and many filtered full-canvas layers are refused before drawing.
    #[test]
    fn filter_cpu_bombs_are_refused() {
        let fx = |prim: &str| {
            format!(
                r#"<svg {NS} width="100" height="100"><filter id="f" x="-1" y="-1" width="3" height="3">{prim}</filter><rect width="100" height="100" filter="url(#f)"/></svg>"#
            )
        };
        let morph = fx(r#"<feMorphology operator="dilate" radius="1000"/>"#);
        assert_eq!(rasterise_quickly(&morph).unwrap_err(), SvgError::TooCostly);
        let turb = fx(r#"<feTurbulence baseFrequency="0.05" numOctaves="1000000000"/>"#);
        assert_eq!(rasterise_quickly(&turb).unwrap_err(), SvgError::TooCostly);
        let kernel = "1 ".repeat(300 * 300);
        let conv = fx(&format!(
            r#"<feConvolveMatrix order="300" kernelMatrix="{kernel}"/>"#
        ));
        assert_eq!(rasterise_quickly(&conv).unwrap_err(), SvgError::TooCostly);
        // Many blurred full-canvas layers.
        let mut s = format!(
            r#"<svg {NS} width="100" height="100"><filter id="b"><feGaussianBlur stdDeviation="50"/></filter>"#
        );
        for _ in 0..2000 {
            s.push_str(r#"<rect width="100" height="100" filter="url(#b)"/>"#);
        }
        s.push_str("</svg>");
        assert_eq!(rasterise_quickly(&s).unwrap_err(), SvgError::TooCostly);
        // An ordinary drop shadow still draws.
        let ok = fx(r#"<feGaussianBlur stdDeviation="3"/>"#);
        assert!(rasterise_quickly(&ok).is_ok());
        // A thin outline: 0.2 user units is 2 px at the 10.24 fit scale,
        // over the default (110 %) region.
        let ok = format!(
            r#"<svg {NS} width="100" height="100"><filter id="f"><feMorphology operator="dilate" radius="0.2"/></filter><circle cx="50" cy="50" r="30" filter="url(#f)"/></svg>"#
        );
        assert!(rasterise_quickly(&ok).is_ok());
        // Radius 2 here is 20 px: (41 × 41) reads per pixel of a 3076² px
        // region, 16 G operations (minutes of CPU): refused.
        let costly = fx(r#"<feMorphology radius="2"/>"#);
        assert_eq!(rasterise_quickly(&costly).unwrap_err(), SvgError::TooCostly);
    }

    /// QA R3: memory bombs: a filter keeping thousands of layer-sized
    /// results, deeply nested opacity layers, and an enormous pattern
    /// tile are refused before anything is allocated.
    #[test]
    fn filter_result_bombs_are_refused() {
        // 1000 primitives over a 5x5-canvas region: ~100 MiB each.
        let floods = r#"<feFlood flood-color="red"/>"#.repeat(1000);
        let s = format!(
            r#"<svg {NS} width="100" height="100"><filter id="f" x="-10" y="-10" width="30" height="30">{floods}</filter><rect width="100" height="100" filter="url(#f)"/></svg>"#
        );
        assert!(matches!(
            rasterise_quickly(&s).unwrap_err(),
            SvgError::OverMemory | SvgError::TooCostly
        ));
    }

    #[test]
    fn nested_layer_bombs_are_refused() {
        // 100 nested isolated groups, each as big as resvg allows.
        let s = format!(
            r#"<svg {NS} width="100" height="100">{}<rect x="-1000" y="-1000" width="3000" height="3000"/>{}</svg>"#,
            r#"<g opacity="0.99">"#.repeat(100),
            "</g>".repeat(100)
        );
        assert!(matches!(
            rasterise_quickly(&s).unwrap_err(),
            SvgError::OverMemory | SvgError::TooCostly
        ));
    }

    #[test]
    fn pattern_bombs_are_refused() {
        // A pattern tile of 20 000 x 20 000 px (1.6 GB) at the fit scale.
        let s = format!(
            r#"<svg {NS} width="10" height="10"><pattern id="p" width="200" height="200" patternUnits="userSpaceOnUse"><rect width="1" height="1" fill="red"/></pattern><rect width="10" height="10" fill="url(#p)"/></svg>"#
        );
        assert!(matches!(
            rasterise_quickly(&s).unwrap_err(),
            SvgError::OverMemory | SvgError::TooCostly
        ));
    }

    #[test]
    fn nested_pattern_bombs_are_refused() {
        // Nested patterns multiply: each level's tile is drawn per use.
        let mut s = format!(
            r#"<svg {NS} width="100" height="100"><pattern id="p0" width="100" height="100" patternUnits="userSpaceOnUse"><rect width="100" height="100" fill="red"/></pattern>"#
        );
        for l in 1..12 {
            s.push_str(&format!(
                r#"<pattern id="p{l}" width="100" height="100" patternUnits="userSpaceOnUse">"#
            ));
            for i in 0..8 {
                s.push_str(&format!(
                    r#"<rect y="{i}" width="100" height="100" fill="url(#p{})"/>"#,
                    l - 1
                ));
            }
            s.push_str("</pattern>");
        }
        s.push_str(r#"<rect width="100" height="100" fill="url(#p11)"/></svg>"#);
        // Refused by the reference expansion before usvg walks it (usvg
        // itself would visit 8^11 subtrees while converting).
        assert_eq!(rasterise_quickly(&s).unwrap_err(), SvgError::TooManyNodes);
        // The same chain through a style sheet's `url()`.
        let rules: String = (0..12)
            .map(|l| format!(".c{l}{{fill:url(#p{l})}}"))
            .collect();
        let mut css = s.replacen("<pattern", &format!("<style>{rules}</style><pattern"), 1);
        for l in 0..12 {
            css = css.replace(
                &format!(r#"fill="url(#p{l})""#),
                &format!(r#"class="c{l}""#),
            );
        }
        assert!(!css.contains(r#"fill="url("#));
        assert!(matches!(
            rasterise_quickly(&css).unwrap_err(),
            SvgError::TooManyNodes | SvgError::TooCostly
        ));
        // A gradient shared by many shapes is fine.
        let mut s = format!(
            r#"<svg {NS} width="10" height="10"><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>"#
        );
        for i in 0..2000 {
            s.push_str(&format!(
                r#"<rect x="{}" width="1" height="1" fill="url(#g)"/>"#,
                i % 10
            ));
        }
        s.push_str("</svg>");
        assert!(rasterise_quickly(&s).is_ok());
        // An ordinary pattern still draws.
        let s = format!(
            r#"<svg {NS} width="10" height="10"><pattern id="p" width="2" height="2" patternUnits="userSpaceOnUse"><rect width="1" height="1" fill="red"/></pattern><rect width="10" height="10" fill="url(#p)"/></svg>"#
        );
        let p = rasterise_quickly(&s).unwrap();
        assert!(p.rgba.chunks(4).any(|c| c == [255, 0, 0, 255]));
    }

    /// QA R3: a tiny dash pattern on many long paths (a million dashes
    /// each) is refused; a normal dashed stroke draws.
    #[test]
    fn dash_bombs_are_refused() {
        let mut s = format!(r#"<svg {NS} width="100" height="100">"#);
        for _ in 0..200 {
            s.push_str(r#"<path d="M0 0L100000 0" stroke="red" stroke-dasharray="0.05"/>"#);
        }
        s.push_str("</svg>");
        assert_eq!(rasterise_quickly(&s).unwrap_err(), SvgError::TooCostly);
        let ok = format!(
            r#"<svg {NS} width="100" height="100"><path d="M0 50L100 50" stroke="red" stroke-width="4" stroke-dasharray="5 5"/></svg>"#
        );
        assert!(rasterise_quickly(&ok).is_ok());
    }

    /// QA R3: NaN and huge transforms, huge blur radii and marker fan-out
    /// do not panic and finish quickly (drawn or refused).
    #[test]
    fn degenerate_geometry_is_bounded() {
        for body in [
            r#"<g transform="scale(1e38)"><rect width="10" height="10"/></g>"#,
            r#"<g transform="matrix(NaN 0 0 NaN 0 0)"><rect width="10" height="10"/></g>"#,
            r#"<g transform="rotate(45) scale(1e20)" opacity=".5"><rect width="10" height="10"/></g>"#,
            r#"<filter id="f"><feGaussianBlur stdDeviation="1e30"/></filter><rect width="10" height="10" filter="url(#f)"/>"#,
            r#"<filter id="f" width="1e30" height="1e30"><feOffset dx="1e30"/></filter><rect width="10" height="10" filter="url(#f)"/>"#,
            r#"<rect width="10" height="10" stroke="red" stroke-width="1e30"/>"#,
        ] {
            let s = format!(r#"<svg {NS} width="10" height="10">{body}</svg>"#);
            let _ = rasterise_quickly(&s);
        }
        // Markers on every vertex of a long polyline, each a filtered layer.
        let pts: String = (0..20_000).map(|i| format!("{i},{} ", i % 7)).collect();
        let s = format!(
            r#"<svg {NS} width="100" height="100"><filter id="f"><feGaussianBlur stdDeviation="20"/></filter><marker id="m" markerWidth="100" markerHeight="100" markerUnits="userSpaceOnUse"><rect width="100" height="100" filter="url(#f)"/></marker><polyline points="{pts}" stroke="red" marker-mid="url(#m)"/></svg>"#
        );
        let _ = rasterise_quickly(&s);
    }

    /// QA R3: every external reference form reaches only our href
    /// resolver (which refuses it) or is ignored by usvg: `href`,
    /// `xlink:href`, `<feImage>`, CSS `url()` in `style` and `<style>`,
    /// `@import`, `<use href="file:…">`. Nothing is drawn from them.
    #[test]
    fn every_external_reference_form_is_refused() {
        use std::sync::Mutex;
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("x.png");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 255]))
            .save(&png)
            .unwrap();
        let svgf = dir.path().join("x.svg");
        std::fs::write(&svgf, SQUARE).unwrap();
        let (p, sv) = (png.display(), svgf.display());
        let s = format!(
            r##"<svg {NS} width="4" height="4">
<style>@import url("file://{sv}"); rect.c {{ fill: url("file://{sv}#g") }} </style>
<filter id="f"><feImage href="file://{p}"/><feImage xlink:href="{p}"/></filter>
<rect width="4" height="4" filter="url(#f)"/>
<image width="4" height="4" href="file://{p}"/>
<image width="4" height="4" xlink:href="http://127.0.0.1:9/{p}"/>
<image width="4" height="4" style="background:url(file://{p})" href="{p}"/>
<use href="file://{sv}#g"/><use xlink:href="{sv}#g"/>
<rect class="c" width="4" height="4" style="fill:url(file://{sv}#g)"/>
<rect width="4" height="4" fill="url({sv}#g)" mask="url({sv}#m)" clip-path="url({sv}#c)"/>
</svg>"##
        );
        // Production rasterise: nothing green, nothing red from x.svg.
        let page = rasterise(s.as_bytes()).unwrap();
        assert!(
            page.rgba.chunks(4).all(|c| c[1] == 0 || c[3] == 0),
            "an external image was drawn"
        );
        assert!(page.rgba.chunks(4).all(|c| c[0] == 0 || c[3] == 0));
        // And the hrefs usvg wants loaded are handed to our resolver
        // only (usvg itself opens nothing: no resources_dir, no fonts).
        let seen = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let mut opts = options();
        let rec = std::sync::Arc::clone(&seen);
        opts.image_href_resolver.resolve_string = Box::new(move |h: &str, _| {
            rec.lock().unwrap().push(h.to_owned());
            None
        });
        assert!(opts.resources_dir.is_none());
        let doc = guard(&s).unwrap();
        let _ = resvg::usvg::Tree::from_xmltree(&doc, &opts).unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|h| h.ends_with("x.png")), "{seen:?}");
    }

    #[test]
    fn text_is_flagged_only_when_it_has_content() {
        let with = format!(
            r#"<svg {NS} width="10" height="10"><text x="1" y="5"><tspan> hi </tspan></text></svg>"#
        );
        assert!(rasterise_quickly(&with).unwrap().text_not_drawn);
        let path = format!(
            r##"<svg {NS} width="10" height="10"><path id="p" d="M0 0L9 9"/><text><textPath href="#p">x</textPath></text></svg>"##
        );
        assert!(rasterise_quickly(&path).unwrap().text_not_drawn);
        let empty = format!(r#"<svg {NS} width="10" height="10"><text> </text></svg>"#);
        assert!(!rasterise_quickly(&empty).unwrap().text_not_drawn);
        assert!(!rasterise_quickly(SQUARE).unwrap().text_not_drawn);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        /// Arbitrary text inside an SVG root never panics.
        #[test]
        fn rasterising_never_panics(body in "[<>/=\"a-z#: 0-9.\\-]{0,200}") {
            let s = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">{body}</svg>"#);
            let _ = rasterise(s.as_bytes());
        }

        /// Arbitrary bytes never panic.
        #[test]
        fn bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = rasterise(&bytes);
        }

        /// QA R3: random filter / pattern / nesting parameters (the
        /// costly knobs) never panic and always finish quickly.
        #[test]
        fn costly_knobs_stay_bounded(
            prim in 0usize..6,
            v in prop_oneof![Just(0.0f64), Just(1e9), Just(-1.0), 0.0f64..2000.0],
            n in 1usize..40,
            nest in 0usize..40,
            tile in prop_oneof![Just(1e6f64), 0.01f64..500.0],
        ) {
            let p = match prim {
                0 => format!(r#"<feMorphology radius="{v}"/>"#),
                1 => format!(r#"<feTurbulence baseFrequency="0.1" numOctaves="{v}"/>"#),
                2 => format!(r#"<feGaussianBlur stdDeviation="{v}"/>"#),
                3 => format!(r#"<feOffset dx="{v}"/>"#),
                4 => format!(r#"<feDropShadow stdDeviation="{v}"/>"#),
                _ => r#"<feFlood flood-color="red"/>"#.to_owned(),
            }
            .repeat(n);
            let s = format!(
                r#"<svg {NS} width="50" height="50"><filter id="f" x="-5" y="-5" width="11" height="11">{p}</filter><pattern id="t" width="{tile}" height="{tile}" patternUnits="userSpaceOnUse"><circle r="1" fill="red"/></pattern>{}<rect width="50" height="50" fill="url(#t)" filter="url(#f)"/>{}</svg>"#,
                r#"<g opacity=".9">"#.repeat(nest),
                "</g>".repeat(nest)
            );
            let _ = rasterise_quickly(&s);
        }
    }
}
