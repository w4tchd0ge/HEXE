//! Magic-byte classifier over a **decoded** body (design §4.2).
//!
//! `Content-Type` never decides: a server (or an attacker) can label HTML
//! as `image/png`. [`classify`] looks only at bytes, in this order:
//!
//! 1. raster image magic at offset 0 (PNG, JPEG, GIF, WebP, BMP with a
//!    plausible DIB header, ICO with at least one image);
//! 2. `%PDF-` at offset 0;
//! 3. markup: after an optional BOM, whitespace, comments, processing
//!    instructions (`<?xml …?>`) and a doctype, the first element decides:
//!    `<svg` (or `<x:svg`) → SVG; `<!doctype html`, or one of the WHATWG
//!    "unknown type" HTML tags (`html`, `head`, `body`, `script`, `div`, …)
//!    → HTML;
//! 4. `%PDF-` within the first 1024 bytes (readers accept leading junk);
//! 5. anything else → [`Category::Other`].
//!
//! Only the first [`CLASSIFY_WINDOW`] bytes are read, so the work is
//! bounded whatever the body's size. AVIF/HEIF (`ftyp` brands) are
//! `Other` until a renderer can decode them.

use super::Category;

/// Bytes of the body the classifier reads at most.
pub const CLASSIFY_WINDOW: usize = 64 * 1024;

/// Where `%PDF-` may start (design §4.2).
const PDF_WINDOW: usize = 1024;

/// HTML tags that identify an HTML document when they open it (WHATWG MIME
/// sniffing, "rules for identifying an unknown MIME type"), lowercase.
const HTML_TAGS: [&[u8]; 17] = [
    b"html", b"head", b"body", b"script", b"iframe", b"h1", b"div", b"font", b"table", b"a",
    b"style", b"title", b"b", b"br", b"p", b"meta", b"link",
];

/// DIB header sizes a BMP may carry (BITMAPCOREHEADER … BITMAPV5HEADER).
const DIB_SIZES: [u32; 7] = [12, 40, 52, 56, 64, 108, 124];

/// Classifies a decoded body by its leading bytes.
pub fn classify(body: &[u8]) -> Category {
    let b = body.get(..CLASSIFY_WINDOW.min(body.len())).unwrap_or(body);
    if is_raster(b) {
        return Category::RasterImage;
    }
    if b.starts_with(b"%PDF-") {
        return Category::Pdf;
    }
    if let Some(c) = markup(b) {
        return c;
    }
    let head = b.get(..PDF_WINDOW.min(b.len())).unwrap_or_default();
    if head.windows(5).any(|w| w == b"%PDF-") {
        return Category::Pdf;
    }
    Category::Other
}

/// Code units of a UTF-16 prefix decoded to its ASCII skeleton for the
/// markup check (far past any prolog).
const UTF16_UNITS: usize = 4096;

/// Like [`classify`], but a declared `charset` lets UTF-16 markup be
/// recognised (QA-160, QA-390). Magic bytes still decide first: the charset
/// is consulted only when the raw bytes classify as [`Category::Other`],
/// and only to decode a bounded ASCII prefix for the markup check — so a
/// server cannot relabel a raster image as HTML, and no XML entity is ever
/// expanded here (the root element alone decides, as in [`markup`]).
pub fn classify_with_charset(body: &[u8], charset: Option<&str>) -> Category {
    let c = classify(body);
    if c != Category::Other {
        return c;
    }
    markup_utf16(body, charset).unwrap_or(Category::Other)
}

/// SVG or HTML from a UTF-16 body: a UTF-16 byte-order mark, or a declared
/// UTF-16 `charset`, decides the layout; a bounded prefix is reduced to its
/// ASCII skeleton (non-ASCII units become a byte that ends every name) and
/// run through [`markup`]. `None` when the body is not UTF-16 markup.
fn markup_utf16(body: &[u8], charset: Option<&str>) -> Option<Category> {
    let (le, data) = utf16_layout(body, charset)?;
    let (pairs, _) = data.as_chunks::<2>();
    let mut ascii = Vec::with_capacity(UTF16_UNITS.min(pairs.len()));
    for pair in pairs.iter().take(UTF16_UNITS) {
        let u = if le {
            u16::from_le_bytes(*pair)
        } else {
            u16::from_be_bytes(*pair)
        };
        ascii.push(if u < 0x80 { u as u8 } else { 0xff });
    }
    markup(&ascii)
}

/// Whether `body` is UTF-16 (and little-endian), with the bytes after any
/// byte-order mark: a UTF-16 BOM decides, else a declared UTF-16 `charset`.
fn utf16_layout<'a>(body: &'a [u8], charset: Option<&str>) -> Option<(bool, &'a [u8])> {
    if let Some(rest) = body.strip_prefix(&[0xff, 0xfe]) {
        return Some((true, rest));
    }
    if let Some(rest) = body.strip_prefix(&[0xfe, 0xff]) {
        return Some((false, rest));
    }
    match charset?.trim().to_ascii_lowercase().as_str() {
        "utf-16" | "utf-16le" | "utf16" | "utf16le" | "ucs-2" | "unicode" => Some((true, body)),
        "utf-16be" | "utf16be" => Some((false, body)),
        _ => None,
    }
}

/// True when the decoded body is a renderable image — a raster image or an
/// SVG — by its magic bytes alone. The Chromium image policy (R6) confirms
/// a looked-up or fetched body with this before serving it to the browser,
/// so a server (or attacker) cannot pass HTML off as an image.
pub fn is_image(body: &[u8]) -> bool {
    matches!(classify(body), Category::RasterImage | Category::Svg)
}

/// The image MIME type the decoded body's magic bytes identify, for a
/// `Fetch.fulfillRequest` content-type (R6). `Content-Type` is never
/// trusted; the sniff decides. `None` when the body is not an image.
pub fn image_mime(body: &[u8]) -> Option<&'static str> {
    let b = body.get(..CLASSIFY_WINDOW.min(body.len())).unwrap_or(body);
    let at = |i: usize, p: &[u8]| b.get(i..i + p.len()) == Some(p);
    if at(0, b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if at(0, b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        Some("image/gif")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Some("image/webp")
    } else if is_raster(b) && at(0, b"BM") {
        Some("image/bmp")
    } else if is_raster(b) && at(0, b"\x00\x00\x01\x00") {
        Some("image/x-icon")
    } else if matches!(classify(b), Category::Svg) {
        Some("image/svg+xml")
    } else {
        None
    }
}

/// The category a `Content-Type` value claims (for the mismatch note),
/// `None` when it names none of them.
pub fn hinted_category(content_type: &str) -> Option<Category> {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match essence.as_str() {
        "image/svg+xml" => Some(Category::Svg),
        "text/html" | "application/xhtml+xml" => Some(Category::Html),
        "application/pdf" | "application/x-pdf" => Some(Category::Pdf),
        e if e.starts_with("image/") => Some(Category::RasterImage),
        _ => None,
    }
}

fn is_raster(b: &[u8]) -> bool {
    let at = |i: usize, p: &[u8]| b.get(i..i + p.len()) == Some(p);
    let le32 = |i: usize| {
        b.get(i..i + 4)
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
            .map(u32::from_le_bytes)
    };
    at(0, b"\x89PNG\r\n\x1a\n")
        || at(0, b"\xff\xd8\xff")
        || at(0, b"GIF87a")
        || at(0, b"GIF89a")
        || (at(0, b"RIFF") && at(8, b"WEBP"))
        // "BM" alone starts ordinary text; require a known DIB header.
        || (at(0, b"BM") && le32(14).is_some_and(|n| DIB_SIZES.contains(&n)))
        // ICO: reserved 0, type 1, then a non-zero image count.
        || (at(0, b"\x00\x00\x01\x00") && b.get(4..6).is_some_and(|n| n != [0, 0]))
}

/// SVG or HTML from the first element, skipping the prolog.
fn markup(b: &[u8]) -> Option<Category> {
    let mut i = 0;
    if b.starts_with(b"\xef\xbb\xbf") {
        i = 3;
    }
    loop {
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let rest = b.get(i..)?;
        if rest.first() != Some(&b'<') {
            return None;
        }
        if rest.starts_with(b"<!--") {
            i += 4 + find(rest.get(4..)?, b"-->")? + 3;
            continue;
        }
        if rest.starts_with(b"<?") {
            i += 2 + find(rest.get(2..)?, b"?>")? + 2;
            continue;
        }
        if starts_ci(rest, b"<!doctype") {
            let close = doctype_end(rest)?;
            let decl = rest.get(9..close).unwrap_or_default();
            let name = trim_start(decl);
            if starts_ci(name, b"html") && ends_name(name.get(4)) {
                return Some(Category::Html);
            }
            // `<!DOCTYPE svg PUBLIC …>`, or another doctype: the root
            // element decides.
            i += close + 1;
            continue;
        }
        return element(rest.get(1..).unwrap_or_default());
    }
}

/// The category of the element whose name starts `s` (just after `<`).
fn element(s: &[u8]) -> Option<Category> {
    let end = s
        .iter()
        .position(|c| !(c.is_ascii_alphanumeric() || matches!(c, b':' | b'-' | b'_' | b'.')))
        .unwrap_or(s.len());
    let name = s.get(..end)?;
    if !ends_name(s.get(end)) {
        return None;
    }
    // A namespace prefix (`svg:svg`) counts for SVG.
    let local = name.rsplit(|c| *c == b':').next().unwrap_or(name);
    if local == b"svg" {
        return Some(Category::Svg);
    }
    let lower = name.to_ascii_lowercase();
    HTML_TAGS
        .contains(&lower.as_slice())
        .then_some(Category::Html)
}

/// The index of a doctype's closing `>` in `rest` (which starts at
/// `<!doctype`), skipping an internal subset `[ … ]` whose declarations may
/// themselves hold `>` (`<!DOCTYPE svg [<!ENTITY ns_svg "…">]>`, Illustrator
/// and old Inkscape output; QA-160). No entity is expanded — the subset is
/// only stepped over so the real `>` is found and the root element can
/// decide. `None` when the doctype is never closed.
fn doctype_end(rest: &[u8]) -> Option<usize> {
    let mut i = 9; // past `<!doctype`
    while let Some(&b) = rest.get(i) {
        match b {
            b'[' => {
                let sub = rest.get(i + 1..)?;
                i += 1 + find(sub, b"]")? + 1;
            }
            b'>' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// True if `next` may follow a tag or doctype name: whitespace, `>`, `/`,
/// or the end of the window.
fn ends_name(next: Option<&u8>) -> bool {
    match next {
        None => true,
        Some(c) => c.is_ascii_whitespace() || matches!(c, b'>' | b'/'),
    }
}

fn starts_ci(s: &[u8], p: &[u8]) -> bool {
    s.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p))
}

fn trim_start(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|c| c.is_ascii_whitespace()).count();
    s.get(n..).unwrap_or_default()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn magic_bytes() {
        let bmp = {
            let mut v = b"BM".to_vec();
            v.extend([0u8; 12]);
            v.extend(40u32.to_le_bytes());
            v
        };
        for (body, want) in [
            (&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], Category::RasterImage),
            (b"\xff\xd8\xff\xe0\0\x10JFIF", Category::RasterImage),
            (b"GIF89a\x01\0\x01\0", Category::RasterImage),
            (b"GIF87a", Category::RasterImage),
            (b"RIFF\x24\0\0\0WEBPVP8 ", Category::RasterImage),
            (&bmp, Category::RasterImage),
            (b"\0\0\x01\0\x01\0\x10\x10", Category::RasterImage),
            (b"%PDF-1.7\n%\xe2\xe3", Category::Pdf),
            (b"junk\r\n%PDF-1.4", Category::Pdf),
            (b"<svg xmlns='http://www.w3.org/2000/svg'/>", Category::Svg),
            (
                b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- c -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x\">\n<svg>",
                Category::Svg,
            ),
            (b"<svg:svg xmlns:svg='x'>", Category::Svg),
            (b"<!DOCTYPE html><title>x</title>", Category::Html),
            (b"  \n<!doctype HTML>", Category::Html),
            (b"<!-- hi --><HTML lang=en>", Category::Html),
            (b"<?xml version='1.0'?><html xmlns='http://www.w3.org/1999/xhtml'>", Category::Html),
            (b"<div>x</div>", Category::Html),
            (b"<p>", Category::Html),
            (b"<b>", Category::Html),
            (b"<body", Category::Html),
            (b"{\"a\":1}", Category::Other),
            (b"BMW drives", Category::Other),
            (b"BM", Category::Other),
            (b"\0\0\x01\0\0\0", Category::Other),
            (b"<?xml version='1.0'?><rss>", Category::Other),
            (b"<bogus>", Category::Other),
            (b"<pre>", Category::Other),
            (b"<svgx>", Category::Other),
            (b"<!-- never closed <svg>", Category::Other),
            (b"", Category::Other),
            (b"RIFF\0\0\0\0WAVE", Category::Other),
        ] {
            assert_eq!(classify(body), want, "{:?}", String::from_utf8_lossy(body));
        }
    }

    #[test]
    fn image_magic_and_mime() {
        for (body, mime) in [
            (&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], Some("image/png")),
            (b"\xff\xd8\xff\xe0\0\x10JFIF", Some("image/jpeg")),
            (b"GIF89a\x01\0\x01\0", Some("image/gif")),
            (b"RIFF\x24\0\0\0WEBPVP8 ", Some("image/webp")),
            (b"\0\0\x01\0\x01\0\x10\x10", Some("image/x-icon")),
            (
                b"<svg xmlns='http://www.w3.org/2000/svg'/>",
                Some("image/svg+xml"),
            ),
            (b"<!doctype html>", None),
            (b"%PDF-1.7", None),
            (b"{\"a\":1}", None),
            (b"", None),
        ] {
            assert_eq!(
                image_mime(body),
                mime,
                "{:?}",
                String::from_utf8_lossy(body)
            );
            assert_eq!(
                is_image(body),
                mime.is_some(),
                "{:?}",
                String::from_utf8_lossy(body)
            );
        }
        // HTML dressed up as image/png is still not an image.
        assert!(!is_image(b"<html>"));
    }

    #[test]
    fn content_type_is_only_a_hint() {
        assert_eq!(hinted_category("image/png"), Some(Category::RasterImage));
        assert_eq!(
            hinted_category("Image/SVG+XML; charset=utf-8"),
            Some(Category::Svg)
        );
        assert_eq!(
            hinted_category("text/html;charset=UTF-8"),
            Some(Category::Html)
        );
        assert_eq!(hinted_category("application/pdf"), Some(Category::Pdf));
        assert_eq!(hinted_category("application/json"), None);
        // HTML labelled as an image is still HTML.
        assert_eq!(classify(b"<!doctype html>"), Category::Html);
    }

    /// QA-160: a doctype with an internal subset (`[ … ]`, whose
    /// declarations hold `>`) is stepped over so the root element still
    /// decides; no entity is expanded here.
    #[test]
    fn doctype_entity_subset_still_finds_the_root() {
        for (body, want) in [
            (
                &br#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY ns_svg "http://www.w3.org/2000/svg">]><svg xmlns="&ns_svg;"/>"#[..],
                Category::Svg,
            ),
            (
                br#"<!DOCTYPE svg [<!ENTITY a "x"><!ENTITY b "&a;&a;">]><svg/>"#,
                Category::Svg,
            ),
            (
                br#"<!DOCTYPE html [<!ENTITY nbsp "&#160;">]><title>x</title>"#,
                Category::Html,
            ),
            // An unclosed internal subset is not markup (not misread).
            (br#"<!DOCTYPE svg [<!ENTITY a "x"><svg/>"#, Category::Other),
        ] {
            assert_eq!(classify(body), want, "{:?}", String::from_utf8_lossy(body));
        }
    }

    /// QA-160 / QA-390: UTF-16 markup is recognised through its byte-order
    /// mark or a declared charset, so UTF-16 SVG/HTML is not mislabelled as
    /// "something else".
    #[test]
    fn utf16_markup_is_classified_with_its_charset() {
        let utf16le = |s: &str| {
            let mut v = vec![0xff, 0xfe];
            for u in s.encode_utf16() {
                v.extend(u.to_le_bytes());
            }
            v
        };
        let utf16be = |s: &str| {
            let mut v = vec![0xfe, 0xff];
            for u in s.encode_utf16() {
                v.extend(u.to_be_bytes());
            }
            v
        };
        // Raw bytes alone (NULs between ASCII) still look like "something
        // else": only the BOM or the charset reveals the markup.
        let svg = "<?xml version=\"1.0\"?>\n<svg xmlns=\"x\"/>";
        assert_eq!(classify(&utf16le(svg)[2..]), Category::Other);
        assert_eq!(
            classify_with_charset(&utf16le(svg), None),
            Category::Svg,
            "LE BOM"
        );
        assert_eq!(
            classify_with_charset(&utf16be(svg), None),
            Category::Svg,
            "BE BOM"
        );
        // No BOM, declared charset only.
        let no_bom: Vec<u8> = utf16le(svg)[2..].to_vec();
        assert_eq!(
            classify_with_charset(&no_bom, Some("utf-16le")),
            Category::Svg
        );
        assert_eq!(
            classify_with_charset(&utf16le("<!doctype html><title>x</title>"), None),
            Category::Html
        );
        // A raster image is never relabelled through a charset hint.
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        assert_eq!(
            classify_with_charset(png, Some("utf-16le")),
            Category::RasterImage
        );
        // Plain UTF-8 markup is unaffected.
        assert_eq!(classify_with_charset(b"<svg/>", None), Category::Svg);
    }

    #[test]
    fn only_the_window_is_read() {
        let mut big = vec![b' '; CLASSIFY_WINDOW];
        big.extend_from_slice(b"<svg>");
        assert_eq!(classify(&big), Category::Other);
    }

    fn markup_prefix() -> impl Strategy<Value = Vec<u8>> {
        prop::collection::vec(
            prop_oneof![
                Just(b" ".to_vec()),
                Just(b"\n\t".to_vec()),
                Just(b"<!-- x -->".to_vec()),
                Just(b"<?xml version='1.0'?>".to_vec()),
            ],
            0..6,
        )
        .prop_map(|v| v.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        #[test]
        fn never_panics(body in prop::collection::vec(any::<u8>(), 0..4096)) {
            let _ = classify(&body);
        }

        #[test]
        fn raster_magic_wins_whatever_follows(
            magic in prop_oneof![
                Just(b"\x89PNG\r\n\x1a\n".to_vec()),
                Just(b"\xff\xd8\xff".to_vec()),
                Just(b"GIF89a".to_vec()),
            ],
            rest in prop::collection::vec(any::<u8>(), 0..512),
        ) {
            let mut b = magic;
            b.extend(rest);
            prop_assert_eq!(classify(&b), Category::RasterImage);
        }

        #[test]
        fn pdf_header_wins(rest in prop::collection::vec(any::<u8>(), 0..512)) {
            let mut b = b"%PDF-".to_vec();
            b.extend(rest);
            prop_assert_eq!(classify(&b), Category::Pdf);
        }

        #[test]
        fn svg_root_after_any_prolog(
            prefix in markup_prefix(),
            rest in prop::collection::vec(any::<u8>(), 0..256),
        ) {
            let mut b = prefix;
            b.extend_from_slice(b"<svg ");
            b.extend(rest);
            prop_assert_eq!(classify(&b), Category::Svg);
        }

        #[test]
        fn html_after_any_prolog(
            prefix in markup_prefix(),
            tag in prop::sample::select(HTML_TAGS.to_vec()),
            upper in any::<bool>(),
        ) {
            let mut b = prefix;
            b.push(b'<');
            let tag = if upper { tag.to_ascii_uppercase() } else { tag.to_vec() };
            b.extend(tag);
            b.push(b'>');
            prop_assert_eq!(classify(&b), Category::Html);
        }

        /// Text with no markup, magic or PDF header is never renderable.
        #[test]
        fn plain_text_is_other(s in "[a-zA-Z0-9 ,.{}\":\n]{0,400}") {
            prop_assume!(!s.starts_with("BM"));
            prop_assert_eq!(classify(s.as_bytes()), Category::Other);
        }

        /// Bytes past the window never change the answer.
        #[test]
        fn suffix_past_window_is_ignored(
            head in prop::collection::vec(any::<u8>(), 0..64),
            tail in prop::collection::vec(any::<u8>(), 0..64),
        ) {
            let mut a = head.clone();
            a.resize(CLASSIFY_WINDOW, b' ');
            let mut b = a.clone();
            b.extend(tail);
            prop_assert_eq!(classify(&a), classify(&b));
        }
    }
}
