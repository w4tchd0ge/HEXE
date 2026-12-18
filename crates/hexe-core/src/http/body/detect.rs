//! `Content-Type` classification and structural sniffing.

use super::super::multipart::{unquote, MAX_BOUNDARY_LEN};
use super::super::parse::{header_is, parse_header_params, split_header_value, ParsedMessage};
use super::super::span::Span;
use super::{
    json, BinaryKind, BodyKind, BodyLimits, Bom, ContentCoding, Detection, DetectionSource,
};

/// Detects the body kind of the message `p` parsed from `buf`.
pub fn detect(buf: &[u8], p: &ParsedMessage, limits: &BodyLimits) -> Detection {
    detect_with(buf, p, limits, false)
}

/// [`detect`]; with `decoded` the body is read as it is: the codings the
/// head names (`Content-Encoding`, `Transfer-Encoding: chunked`) were
/// already undone (a decoded view, playtest E6), so none is reported.
pub fn detect_with(buf: &[u8], p: &ParsedMessage, limits: &BodyLimits, decoded: bool) -> Detection {
    let mut media_type = None;
    let mut charset = None;
    let mut declared = None;
    if let Some(ct) = p
        .headers
        .iter()
        .find(|h| header_is(buf, h, b"content-type"))
    {
        let (media, params) = split_header_value(buf, ct.value);
        let params = parse_header_params(buf, params);
        let param = |name: &[u8]| {
            params
                .iter()
                .find(|q| q.name.slice(buf).eq_ignore_ascii_case(name))
                .and_then(|q| q.value)
        };
        charset = param(b"charset")
            .map(|v| v.text(buf).trim().to_ascii_lowercase())
            .filter(|c| !c.is_empty());
        let boundary = param(b"boundary").filter(|b| !b.is_empty());
        let media = media.text(buf).to_ascii_lowercase();
        declared = classify_media(&media, boundary);
        if !media.is_empty() {
            media_type = Some(media);
        }
    }

    let mut content_encoding = Vec::new();
    let mut chunked = false;
    for h in &p.headers {
        let enc = header_is(buf, h, b"content-encoding");
        let te = header_is(buf, h, b"transfer-encoding");
        if decoded || (!enc && !te) {
            continue;
        }
        for coding in h.value.slice(buf).split(|&b| b == b',') {
            let c = String::from_utf8_lossy(coding).trim().to_ascii_lowercase();
            if te {
                chunked |= c == "chunked";
            } else if let Some(c) = classify_coding(&c) {
                content_encoding.push(c);
            }
        }
    }

    let body = p.body.slice(buf);
    let bom = detect_bom(body);
    let sniffed = if body.is_empty() {
        Some(BodyKind::Empty)
    } else if !content_encoding.is_empty() || (chunked && declared.is_some()) {
        None
    } else {
        Some(sniff(buf, p.body, limits.sniff_bytes))
    };

    let (kind, source, mismatch) = match (declared, sniffed) {
        (_, Some(BodyKind::Empty)) => (BodyKind::Empty, DetectionSource::Sniffed, false),
        (Some(d), Some(s)) if d.same_family(&s) => (d, DetectionSource::Both, false),
        (Some(d), s) => (
            d,
            DetectionSource::ContentType,
            s.is_some_and(|s| !compatible(d, s)),
        ),
        (None, Some(s)) => (s, DetectionSource::Sniffed, false),
        // Encoded with no usable Content-Type: the bytes are compressed.
        (None, None) => (
            BodyKind::Binary(BinaryKind::Other),
            DetectionSource::Sniffed,
            false,
        ),
    };
    Detection {
        kind,
        source,
        declared,
        sniffed,
        mismatch,
        media_type,
        charset,
        content_encoding,
        chunked,
        bom,
    }
}

/// True if a body sniffed as `s` is unremarkable under declared kind `d`.
fn compatible(d: BodyKind, s: BodyKind) -> bool {
    use BodyKind as K;
    match (d, s) {
        _ if d.same_family(&s) => true,
        // Sniffing found no structure: weak evidence either way.
        (_, K::PlainText) => true,
        (K::Html, K::Xml) | (K::Xml, K::Html) => true,
        // JSON is valid JavaScript (JSONP endpoints and the like).
        (K::JavaScript, K::Json) => true,
        _ => false,
    }
}

const JS_MEDIA: &[&str] = &[
    "text/javascript",
    "application/javascript",
    "application/x-javascript",
    "text/x-javascript",
    "application/ecmascript",
    "application/x-ecmascript",
    "text/ecmascript",
    "text/jscript",
    "text/livescript",
];

const JSON_MEDIA: &[&str] = &[
    "application/json",
    "text/json",
    "application/x-json",
    "text/x-json",
    "application/jsonrequest",
    "application/x-ndjson",
    "application/ndjson",
    "application/jsonl",
    "application/x-jsonlines",
    "application/json-seq",
];

const BINARY_MEDIA: &[&str] = &[
    "application/octet-stream",
    "application/pdf",
    "application/zip",
    "application/gzip",
    "application/x-gzip",
    "application/x-tar",
    "application/x-7z-compressed",
    "application/x-rar-compressed",
    "application/x-bzip2",
    "application/wasm",
    "application/protobuf",
    "application/x-protobuf",
    "application/x-google-protobuf",
    "application/vnd.google.protobuf",
    "application/x-msgpack",
    "application/msgpack",
    "application/cbor",
    "application/x-shockwave-flash",
    "application/java-archive",
    "application/x-java-serialized-object",
];

/// Maps a lowercased media type to a body kind; `None` for unknown types.
fn classify_media(media: &str, boundary: Option<Span>) -> Option<BodyKind> {
    use BodyKind as K;
    let kind = if media.is_empty() {
        return None;
    } else if JSON_MEDIA.contains(&media) || media.ends_with("+json") {
        K::Json
    } else if media == "text/html" || media == "application/xhtml+xml" {
        K::Html
    } else if media == "text/xml" || media == "application/xml" || media.ends_with("+xml") {
        K::Xml
    } else if media == "application/x-www-form-urlencoded" {
        K::FormUrlEncoded
    } else if media.starts_with("multipart/") {
        K::Multipart { boundary }
    } else if JS_MEDIA.contains(&media) || media.starts_with("text/javascript") {
        K::JavaScript
    } else if media == "text/css" {
        K::Css
    } else if media.starts_with("text/") {
        K::PlainText
    } else if media.starts_with("image/") {
        K::Binary(BinaryKind::Image)
    } else if media.starts_with("font/")
        || media.starts_with("application/font-")
        || media.starts_with("application/x-font-")
        || media == "application/vnd.ms-fontobject"
    {
        K::Binary(BinaryKind::Font)
    } else if media.starts_with("audio/") || media.starts_with("video/") {
        K::Binary(BinaryKind::Media)
    } else if BINARY_MEDIA.contains(&media) || media.starts_with("application/grpc") {
        K::Binary(BinaryKind::Other)
    } else {
        return None;
    };
    Some(kind)
}

fn classify_coding(c: &str) -> Option<ContentCoding> {
    Some(match c {
        "" | "identity" => return None,
        "gzip" | "x-gzip" => ContentCoding::Gzip,
        "deflate" => ContentCoding::Deflate,
        "br" => ContentCoding::Brotli,
        "zstd" => ContentCoding::Zstd,
        "compress" | "x-compress" => ContentCoding::Compress,
        other => ContentCoding::Other(other.to_owned()),
    })
}

fn detect_bom(body: &[u8]) -> Option<Bom> {
    if body.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some(Bom::Utf8)
    } else if body.starts_with(&[0xFF, 0xFE, 0, 0]) {
        Some(Bom::Utf32Le)
    } else if body.starts_with(&[0, 0, 0xFE, 0xFF]) {
        Some(Bom::Utf32Be)
    } else if body.starts_with(&[0xFF, 0xFE]) {
        Some(Bom::Utf16Le)
    } else if body.starts_with(&[0xFE, 0xFF]) {
        Some(Bom::Utf16Be)
    } else {
        None
    }
}

/// Sniffs at most `limit` bytes of `body` (a span of `buf`).
pub(crate) fn sniff(buf: &[u8], body: Span, limit: usize) -> BodyKind {
    let all = body.slice(buf);
    if all.is_empty() {
        return BodyKind::Empty;
    }
    let truncated = all.len() > limit;
    let prefix = all.get(..limit).unwrap_or(all);
    if let Some(k) = magic(prefix) {
        return BodyKind::Binary(k);
    }
    let skip = match detect_bom(prefix) {
        Some(b) if b.is_wide() => return BodyKind::PlainText,
        Some(b) => b.byte_len(),
        None => 0,
    };
    let text = prefix.get(skip..).unwrap_or_default();
    if looks_binary(text) {
        return BodyKind::Binary(BinaryKind::Other);
    }
    let ws = text
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(text.len());
    let t = text.get(ws..).unwrap_or_default();
    match t.first() {
        Some(b'{' | b'[') if json::looks_valid(t, truncated) => return BodyKind::Json,
        Some(b'<') => {
            if let Some(k) = sniff_markup(t) {
                return k;
            }
        }
        _ => {}
    }
    if let Some(b) = sniff_boundary(buf, Span::new(body.start + skip + ws, body.end)) {
        return BodyKind::Multipart { boundary: Some(b) };
    }
    if sniff_js(t) {
        return BodyKind::JavaScript;
    }
    if sniff_css(t) {
        return BodyKind::Css;
    }
    if sniff_form(t) {
        return BodyKind::FormUrlEncoded;
    }
    BodyKind::PlainText
}

/// Binary file signatures.
fn magic(b: &[u8]) -> Option<BinaryKind> {
    use BinaryKind as B;
    let sw = |m: &[u8]| b.starts_with(m);
    if sw(b"\x89PNG\r\n\x1a\n")
        || sw(b"GIF87a")
        || sw(b"GIF89a")
        || sw(&[0xFF, 0xD8, 0xFF])
        || sw(&[0, 0, 1, 0])
        || (sw(b"RIFF") && b.get(8..12) == Some(b"WEBP"))
    {
        Some(B::Image)
    } else if sw(b"wOFF") || sw(b"wOF2") || sw(b"OTTO") || sw(&[0, 1, 0, 0]) {
        Some(B::Font)
    } else if sw(b"ID3")
        || sw(b"OggS")
        || sw(b"fLaC")
        || b.get(4..8) == Some(b"ftyp")
        || sw(&[0x1A, 0x45, 0xDF, 0xA3])
    {
        Some(B::Media)
    } else if sw(b"%PDF-")
        || sw(b"PK\x03\x04")
        || sw(&[0x1F, 0x8B])
        || sw(b"\0asm")
        || sw(b"7z\xBC\xAF")
        || sw(&[0xAC, 0xED, 0x00, 0x05])
    {
        Some(B::Other)
    } else {
        None
    }
}

/// NUL bytes, many control bytes, or mostly invalid UTF-8.
fn looks_binary(t: &[u8]) -> bool {
    if t.is_empty() {
        return false;
    }
    if t.contains(&0) {
        return true;
    }
    let control = t
        .iter()
        .filter(|&&b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B)) || b == 0x7F)
        .count();
    if control * 10 > t.len() {
        return true;
    }
    let invalid: usize = t.utf8_chunks().map(|c| c.invalid().len()).sum();
    invalid * 10 > t.len() * 3
}

fn starts_with_ci(t: &[u8], p: &[u8]) -> bool {
    t.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p))
}

const HTML_TAGS: &[&str] = &[
    "html", "head", "body", "title", "meta", "link", "script", "style", "div", "span", "p", "a",
    "table", "tr", "td", "th", "form", "input", "img", "br", "hr", "h1", "h2", "h3", "h4", "h5",
    "h6", "ul", "ol", "li", "iframe", "nav", "header", "footer", "section", "article", "main",
    "button", "select", "textarea", "label", "center", "font", "b", "i", "u", "strong", "em",
    "pre", "code", "noscript", "base", "frameset", "frame", "object", "embed",
];

/// Classifies a prefix starting with `<`.
fn sniff_markup(mut t: &[u8]) -> Option<BodyKind> {
    // Leading comments are skipped a bounded number of times.
    for _ in 0..16 {
        if t.starts_with(b"<?xml") {
            return Some(BodyKind::Xml);
        }
        if starts_with_ci(t, b"<!doctype") {
            let rest = t.get(9..).unwrap_or_default();
            let ws = rest
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .unwrap_or(rest.len());
            let rest = rest.get(ws..).unwrap_or_default();
            return Some(if starts_with_ci(rest, b"html") {
                BodyKind::Html
            } else {
                BodyKind::Xml
            });
        }
        if t.starts_with(b"<!--") {
            let body = t.get(4..).unwrap_or_default();
            let end = body.windows(3).position(|w| w == b"-->")?;
            let after = body.get(end + 3..).unwrap_or_default();
            let ws = after
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .unwrap_or(after.len());
            t = after.get(ws..).unwrap_or_default();
            if t.first() != Some(&b'<') {
                return None;
            }
            continue;
        }
        let name_bytes = t.get(1..).unwrap_or_default();
        let first = *name_bytes.first()?;
        if !(first.is_ascii_alphabetic() || first == b'_' || first == b':') {
            return None;
        }
        let n = name_bytes
            .iter()
            .position(|&b| !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.')))
            .unwrap_or(name_bytes.len());
        let name =
            String::from_utf8_lossy(name_bytes.get(..n).unwrap_or_default()).to_ascii_lowercase();
        let next = name_bytes.get(n).copied();
        if !matches!(
            next,
            None | Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
        ) {
            return None;
        }
        return Some(if HTML_TAGS.contains(&name.as_str()) {
            BodyKind::Html
        } else {
            BodyKind::Xml
        });
    }
    None
}

/// A multipart body's boundary from its first line: `--token` followed by a
/// line starting `Content-`. The returned span excludes the dashes.
pub(crate) fn sniff_boundary(buf: &[u8], body: Span) -> Option<Span> {
    let t = body.slice(buf);
    if !t.starts_with(b"--") {
        return None;
    }
    let rest = t.get(2..).unwrap_or_default();
    let n = rest
        .iter()
        .take(MAX_BOUNDARY_LEN + 1)
        .position(|&b| b == b'\r' || b == b'\n')?;
    if n == 0 || n > MAX_BOUNDARY_LEN {
        return None;
    }
    let tok = rest.get(..n).unwrap_or_default();
    if !tok.iter().all(|&b| b.is_ascii_graphic() || b == b' ') {
        return None;
    }
    let mut after = rest.get(n..).unwrap_or_default();
    after = after.strip_prefix(b"\r").unwrap_or(after);
    after = after.strip_prefix(b"\n").unwrap_or(after);
    if !starts_with_ci(after, b"content-") {
        return None;
    }
    let start = body.start + 2;
    Some(unquote(buf, Span::new(start, start + n)))
}

/// `kw` followed by a byte satisfying `next`.
fn kw(t: &[u8], kw: &[u8], next: impl Fn(u8) -> bool) -> bool {
    t.starts_with(kw) && t.get(kw.len()).copied().is_some_and(next)
}

const fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// `kw ident` followed by `=`, `;` or `,` (a declaration, not prose).
fn declaration(t: &[u8], keyword: &[u8]) -> bool {
    if !kw(t, keyword, |b| b == b' ' || b == b'\t') {
        return false;
    }
    let rest = t.get(keyword.len()..).unwrap_or_default();
    let rest = rest
        .get(
            rest.iter()
                .position(|&b| b != b' ' && b != b'\t')
                .unwrap_or(rest.len())..,
        )
        .unwrap_or_default();
    let n = rest
        .iter()
        .position(|&b| !is_ident(b))
        .unwrap_or(rest.len());
    if n == 0 {
        return false;
    }
    let rest = rest.get(n..).unwrap_or_default();
    let rest = rest
        .get(
            rest.iter()
                .position(|&b| b != b' ' && b != b'\t')
                .unwrap_or(rest.len())..,
        )
        .unwrap_or_default();
    matches!(rest.first(), Some(b'=' | b';' | b','))
}

/// Conservative JavaScript heuristics on the trimmed prefix.
fn sniff_js(t: &[u8]) -> bool {
    const PREFIXES: &[&[u8]] = &[
        b"\"use strict\"",
        b"'use strict'",
        b"(function",
        b"!function",
        b";(function",
        b"(()=>",
        b"(() =>",
        b"(async function",
        b"//# sourceMappingURL=",
        b"window.",
        b"document.",
        b"globalThis.",
        b"self.webpackChunk",
        b"(self.webpackChunk",
        b"webpackJsonp",
        b"define([",
        b"define(function",
    ];
    if PREFIXES.iter().any(|p| t.starts_with(p)) {
        return true;
    }
    if ["var", "let", "const"]
        .iter()
        .any(|k| declaration(t, k.as_bytes()))
    {
        return true;
    }
    if kw(t, b"function", |b| b == b' ' || b == b'(') {
        let rest = t.get(8..).unwrap_or_default();
        let line_end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        return rest.get(..line_end).is_some_and(|l| l.contains(&b'('));
    }
    if kw(t, b"import", |b| b == b' ') {
        let rest = t.get(7..).unwrap_or_default();
        return matches!(rest.first(), Some(b'{' | b'*' | b'"' | b'\''));
    }
    if kw(t, b"export", |b| b == b' ') {
        let rest = t.get(7..).unwrap_or_default();
        return [
            &b"default "[..],
            b"const ",
            b"function",
            b"class ",
            b"{",
            b"let ",
            b"var ",
            b"async ",
        ]
        .iter()
        .any(|p| rest.starts_with(p));
    }
    false
}

/// Conservative CSS heuristics on the trimmed prefix.
fn sniff_css(t: &[u8]) -> bool {
    const PREFIXES: &[&[u8]] = &[
        b"@charset \"",
        b"@import ",
        b"@media ",
        b"@font-face",
        b"@keyframes ",
        b":root{",
        b":root {",
        b"*{",
        b"* {",
        b"html{",
        b"html {",
        b"body{",
        b"body {",
    ];
    PREFIXES.iter().any(|p| t.starts_with(p))
}

/// `name=value(&name=value)*` with no whitespace or markup characters.
fn sniff_form(t: &[u8]) -> bool {
    let end = t
        .iter()
        .rposition(|b| !matches!(b, b'\r' | b'\n'))
        .map_or(0, |p| p + 1);
    let t = t.get(..end).unwrap_or_default();
    if t.is_empty() {
        return false;
    }
    let name_ok = |b: u8| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'%' | b'.' | b'_' | b'-' | b'~' | b'+' | b'*' | b'[' | b']'
            )
    };
    let value_ok = |b: u8| {
        b.is_ascii_graphic() && !matches!(b, b'<' | b'>' | b'"' | b'{' | b'}' | b'\\' | b'&')
    };
    let pieces: Vec<&[u8]> = t.split(|&b| b == b'&').collect();
    let mut pairs = 0;
    for piece in &pieces {
        if piece.is_empty() {
            continue;
        }
        let (name, value) = match piece.iter().position(|&b| b == b'=') {
            Some(p) => (
                piece.get(..p).unwrap_or_default(),
                Some(piece.get(p + 1..).unwrap_or_default()),
            ),
            None => (*piece, None),
        };
        if name.is_empty() || !name.iter().all(|&b| name_ok(b)) {
            return false;
        }
        if let Some(v) = value {
            if !v.iter().all(|&b| value_ok(b)) {
                return false;
            }
            // A lone `abc=` / `abc==` is more likely base64 than a form.
            if pieces.len() == 1 && (v.is_empty() || v.first() == Some(&b'=')) {
                return false;
            }
            pairs += 1;
        }
    }
    pairs > 0
}
