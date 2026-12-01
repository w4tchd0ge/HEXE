//! The character encoding of an HTML body (R4), in the HTML standard's
//! order: a **byte-order mark**, then the `Content-Type` **`charset`**
//! parameter, then a **`<meta>`** in the first [`PRESCAN`] bytes
//! (`<meta charset>` or `<meta http-equiv="Content-Type" content="…;
//! charset=…">`), then valid UTF-8, else windows-1252. Labels are resolved
//! by the WHATWG Encoding Standard (`encoding_rs`), so `latin1` is
//! windows-1252 and `utf8` is UTF-8 as in browsers.
//!
//! Everything here is bounded and total over any bytes: the prescan reads
//! at most [`PRESCAN`] bytes and never panics.

use std::borrow::Cow;

use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252, X_USER_DEFINED};

/// Bytes the `<meta>` prescan reads (the HTML standard's 1024).
pub const PRESCAN: usize = 1024;

/// Longest charset label kept, bytes (the longest WHATWG label is far
/// shorter; anything longer is not a label).
pub const MAX_LABEL: usize = 40;

/// Bytes sniffed for valid UTF-8 when nothing declares a charset.
const SNIFF: usize = 64 * 1024;

/// Where the encoding came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CharsetSource {
    /// A byte-order mark.
    Bom,
    /// The `Content-Type` header's `charset` parameter.
    ContentType,
    /// A `<meta>` in the first [`PRESCAN`] bytes.
    Meta,
    /// Nothing declared; the bytes are valid UTF-8.
    Sniffed,
    /// Nothing declared and not UTF-8: windows-1252, as browsers do.
    Default,
}

impl CharsetSource {
    /// Short description (`<meta>`), for notes.
    pub fn describe(self) -> &'static str {
        match self {
            CharsetSource::Bom => "byte-order mark",
            CharsetSource::ContentType => "Content-Type",
            CharsetSource::Meta => "<meta>",
            CharsetSource::Sniffed => "valid UTF-8",
            CharsetSource::Default => "default",
        }
    }
}

/// An HTML body's encoding and where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Charset {
    /// The encoding.
    pub encoding: &'static Encoding,
    /// Where it came from.
    pub source: CharsetSource,
    /// Bytes of byte-order mark at the start of the body (0 without one).
    pub bom_len: usize,
}

impl Charset {
    /// The encoding's name (`windows-1252`).
    pub fn name(&self) -> &'static str {
        self.encoding.name()
    }

    /// True for UTF-8.
    pub fn is_utf8(&self) -> bool {
        self.encoding == UTF_8
    }
}

/// The `charset` parameter of a `Content-Type` value, lowercased and
/// unquoted; `None` if absent, empty, longer than [`MAX_LABEL`] or not
/// printable ASCII.
pub fn content_type_charset(value: &[u8]) -> Option<String> {
    let mut params = value.split(|&b| b == b';');
    params.next()?;
    for p in params {
        let Some(eq) = p.iter().position(|&b| b == b'=') else {
            continue;
        };
        let (name, v) = p.split_at(eq);
        if !name.trim_ascii().eq_ignore_ascii_case(b"charset") {
            continue;
        }
        let v = v.get(1..).unwrap_or_default().trim_ascii();
        let v = v
            .strip_prefix(b"\"")
            .map(|q| q.split(|&b| b == b'"').next().unwrap_or_default())
            .unwrap_or(v)
            .trim_ascii();
        return label(v);
    }
    None
}

/// `v` as a label: non-empty printable ASCII within [`MAX_LABEL`].
fn label(v: &[u8]) -> Option<String> {
    if v.is_empty() || v.len() > MAX_LABEL || !v.iter().all(u8::is_ascii_graphic) {
        return None;
    }
    Some(String::from_utf8_lossy(v).to_ascii_lowercase())
}

/// The encoding of `body` given the header's `charset` (see the
/// [module docs](self)).
pub fn detect(body: &[u8], header: Option<&str>) -> Charset {
    if let Some((encoding, bom_len)) = Encoding::for_bom(body) {
        return Charset {
            encoding,
            source: CharsetSource::Bom,
            bom_len,
        };
    }
    let declared = |encoding, source| Charset {
        encoding,
        source,
        bom_len: 0,
    };
    if let Some(e) = header.and_then(|l| Encoding::for_label(l.as_bytes())) {
        // `replacement` (ISO-2022-KR, HZ, …) decodes everything to one
        // U+FFFD; showing the bytes as windows-1252 is more useful here.
        if e != encoding_rs::REPLACEMENT {
            return declared(e, CharsetSource::ContentType);
        }
    }
    if let Some(e) = prescan(body.get(..PRESCAN.min(body.len())).unwrap_or(body)) {
        return declared(e, CharsetSource::Meta);
    }
    let sample = body.get(..SNIFF.min(body.len())).unwrap_or(body);
    let utf8 = match std::str::from_utf8(sample) {
        Ok(_) => true,
        // A character cut by the sample's end is still UTF-8.
        Err(e) => e.error_len().is_none() && sample.len() < body.len(),
    };
    if utf8 {
        declared(UTF_8, CharsetSource::Sniffed)
    } else {
        declared(WINDOWS_1252, CharsetSource::Default)
    }
}

/// `body` decoded with `charset` (byte-order mark removed); true if some
/// bytes were malformed (each became U+FFFD).
pub fn decode<'a>(body: &'a [u8], charset: &Charset) -> (Cow<'a, str>, bool) {
    let rest = body.get(charset.bom_len..).unwrap_or_default();
    charset.encoding.decode_without_bom_handling(rest)
}

/// The encoding a `<meta>` in `head` declares (the HTML standard's
/// prescan, simplified: comments and other tags are skipped with their
/// quoted attribute values, so a `<meta` inside one is not seen).
pub fn prescan(head: &[u8]) -> Option<&'static Encoding> {
    let n = head.len();
    let at = |i: usize| head.get(i).copied();
    let mut i = 0;
    while i < n {
        if at(i) != Some(b'<') {
            i += 1;
            continue;
        }
        let rest = head.get(i..).unwrap_or_default();
        if rest.starts_with(b"<!--") {
            // `<!-->` closes at once (the standard looks for `-->` from
            // the `<!--`'s own dashes).
            i = find(head, i + 2, b"-->").map_or(n, |e| e + 3);
        } else if starts_ci(rest, b"<meta")
            && at(i + 5).is_some_and(|b| b.is_ascii_whitespace() || b == b'/')
        {
            let (attrs, end) = attributes(head, i + 5);
            if let Some(e) = meta_encoding(&attrs) {
                return Some(e);
            }
            i = end;
        } else if at(i + 1).is_some_and(|b| b.is_ascii_alphabetic())
            || (at(i + 1) == Some(b'/') && at(i + 2).is_some_and(|b| b.is_ascii_alphabetic()))
        {
            // Another tag: skip its name, then its attributes (quoted
            // values may hold `>`).
            let mut j = i + 1;
            while at(j).is_some_and(|b| !b.is_ascii_whitespace() && b != b'>') {
                j += 1;
            }
            i = attributes(head, j).1;
        } else if rest.starts_with(b"<!") || rest.starts_with(b"</") || rest.starts_with(b"<?") {
            i = find(head, i + 2, b">").map_or(n, |e| e + 1);
        } else {
            i += 1;
        }
    }
    None
}

/// What a `<meta>`'s attributes declare.
fn meta_encoding(attrs: &[Attr]) -> Option<&'static Encoding> {
    // The first of each name counts.
    let get = |name: &[u8]| {
        attrs
            .iter()
            .find(|(k, _)| k.as_slice() == name)
            .map(|(_, v)| v.as_slice())
    };
    let pragma = get(b"http-equiv").is_some_and(|v| v.eq_ignore_ascii_case(b"content-type"));
    let label = match (get(b"charset"), get(b"content")) {
        (Some(c), _) => c.trim_ascii(),
        (None, Some(content)) if pragma => charset_in_content(content)?,
        _ => return None,
    };
    let e = Encoding::for_label(label)?;
    // A document that could be read as ASCII to find this cannot be
    // UTF-16; `x-user-defined` means windows-1252 here.
    Some(if e == UTF_16BE || e == UTF_16LE {
        UTF_8
    } else if e == X_USER_DEFINED {
        WINDOWS_1252
    } else if e == encoding_rs::REPLACEMENT {
        return None;
    } else {
        e
    })
}

/// The charset named in a `content="text/html; charset=…"` value (the
/// HTML standard's "extracting a character encoding from a meta element").
fn charset_in_content(s: &[u8]) -> Option<&[u8]> {
    let mut from = 0;
    loop {
        let rel = find_ci(s.get(from..)?, b"charset")?;
        let mut i = from + rel + 7;
        while s.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if s.get(i) != Some(&b'=') {
            from = i;
            continue;
        }
        i += 1;
        while s.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        return match s.get(i) {
            Some(&q @ (b'"' | b'\'')) => {
                let v = s.get(i + 1..)?;
                let end = v.iter().position(|&b| b == q)?;
                v.get(..end)
            }
            Some(_) => {
                let v = s.get(i..)?;
                let end = v
                    .iter()
                    .position(|&b| b.is_ascii_whitespace() || b == b';')
                    .unwrap_or(v.len());
                v.get(..end)
            }
            None => None,
        };
    }
}

/// One attribute: lowercased name and raw value.
type Attr = (Vec<u8>, Vec<u8>);

/// Attributes from `i` up to the tag's `>` (names lowercased), and the
/// index just past it (or the end of `s`). At most 64 are kept.
fn attributes(s: &[u8], mut i: usize) -> (Vec<Attr>, usize) {
    const MAX_ATTRS: usize = 64;
    let mut out = Vec::new();
    let n = s.len();
    let at = |i: usize| s.get(i).copied();
    loop {
        while at(i).is_some_and(|b| b.is_ascii_whitespace() || b == b'/') {
            i += 1;
        }
        match at(i) {
            None => return (out, n),
            Some(b'>') => return (out, i + 1),
            Some(_) => {}
        }
        let start = i;
        // The first character may be `=` (the standard keeps it).
        i += 1;
        while at(i).is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'/')) {
            i += 1;
        }
        let name = s.get(start..i).unwrap_or_default().to_ascii_lowercase();
        while at(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1;
        }
        let mut value = Vec::new();
        if at(i) == Some(b'=') {
            i += 1;
            while at(i).is_some_and(|b| b.is_ascii_whitespace()) {
                i += 1;
            }
            match at(i) {
                Some(q @ (b'"' | b'\'')) => {
                    let end = find(s, i + 1, &[q]).unwrap_or(n);
                    value = s.get(i + 1..end).unwrap_or_default().to_vec();
                    i = end.saturating_add(1);
                }
                _ => {
                    let start = i;
                    while at(i).is_some_and(|b| !b.is_ascii_whitespace() && b != b'>') {
                        i += 1;
                    }
                    value = s.get(start..i).unwrap_or_default().to_vec();
                }
            }
        }
        if out.len() < MAX_ATTRS {
            out.push((name, value));
        }
    }
}

/// Index of `needle` in `s` at or after `from`.
fn find(s: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    s.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// Index of `needle` in `s`, ASCII case-insensitive.
fn find_ci(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

fn starts_ci(s: &[u8], prefix: &[u8]) -> bool {
    s.get(..prefix.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{SHIFT_JIS, UTF_16LE as U16LE, WINDOWS_1251};
    use proptest::prelude::*;

    #[test]
    fn header_parameter() {
        let ct = |s: &str| content_type_charset(s.as_bytes());
        assert_eq!(ct("text/html; charset=UTF-8").as_deref(), Some("utf-8"));
        assert_eq!(
            ct("text/html;CHARSET = \"Shift_JIS\" ; x=1").as_deref(),
            Some("shift_jis")
        );
        assert_eq!(
            ct("text/html; foo=bar;charset=koi8-r").as_deref(),
            Some("koi8-r")
        );
        assert_eq!(ct("text/html"), None);
        assert_eq!(ct("text/html; charset="), None);
        assert_eq!(ct("text/html; charset=\"\""), None);
        assert_eq!(ct(&format!("text/html; charset={}", "x".repeat(41))), None);
        assert_eq!(ct("text/html; charset=a\x1bb"), None);
    }

    #[test]
    fn order_is_bom_then_header_then_meta() {
        let meta = b"<html><head><meta charset=\"windows-1251\"></head>";
        // BOM beats everything.
        let mut bom = b"\xef\xbb\xbf".to_vec();
        bom.extend_from_slice(meta);
        let c = detect(&bom, Some("shift_jis"));
        assert_eq!(
            (c.encoding, c.source, c.bom_len),
            (UTF_8, CharsetSource::Bom, 3)
        );
        let c = detect(b"\xff\xfe<\0h\0", None);
        assert_eq!((c.encoding, c.bom_len), (U16LE, 2));
        // The header beats <meta>.
        let c = detect(meta, Some("shift_jis"));
        assert_eq!(
            (c.encoding, c.source),
            (SHIFT_JIS, CharsetSource::ContentType)
        );
        // An unknown header label is ignored.
        let c = detect(meta, Some("no-such-charset"));
        assert_eq!((c.encoding, c.source), (WINDOWS_1251, CharsetSource::Meta));
        // Nothing declared: UTF-8 if valid, else windows-1252.
        let c = detect("<p>héllo</p>".as_bytes(), None);
        assert_eq!((c.encoding, c.source), (UTF_8, CharsetSource::Sniffed));
        let c = detect(b"<p>h\xe9llo</p>", None);
        assert_eq!(
            (c.encoding, c.source),
            (WINDOWS_1252, CharsetSource::Default)
        );
        // WHATWG labels: latin1 is windows-1252.
        assert_eq!(detect(b"", Some("latin1")).encoding, WINDOWS_1252);
    }

    #[test]
    fn meta_forms() {
        let p = |s: &str| prescan(s.as_bytes()).map(Encoding::name);
        assert_eq!(p("<meta charset=koi8-r>"), Some("KOI8-R"));
        assert_eq!(p("<META CHARSET='Shift_JIS'/>"), Some("Shift_JIS"));
        assert_eq!(
            p(r#"<meta http-equiv="Content-Type" content="text/html; charset=windows-1251">"#),
            Some("windows-1251")
        );
        assert_eq!(
            p(r#"<meta content='text/html;charset="euc-jp"' http-equiv=content-type>"#),
            Some("EUC-JP")
        );
        // `content` without the pragma does not count.
        assert_eq!(p(r#"<meta content="text/html; charset=koi8-r">"#), None);
        // UTF-16 in <meta> means UTF-8; x-user-defined means windows-1252.
        assert_eq!(p("<meta charset=utf-16le>"), Some("UTF-8"));
        assert_eq!(p("<meta charset=x-user-defined>"), Some("windows-1252"));
        // Comments, other tags' quoted values and script text are not meta.
        assert_eq!(p("<!-- <meta charset=koi8-r> --><p>"), None);
        assert_eq!(p(r#"<a title="<meta charset=koi8-r>">x</a>"#), None);
        // Past the prescan window it is not seen.
        let late = format!("{}<meta charset=koi8-r>", " ".repeat(PRESCAN));
        assert_eq!(detect(late.as_bytes(), None).source, CharsetSource::Sniffed);
        // The first declaration wins.
        assert_eq!(
            p("<meta charset=koi8-r><meta charset=euc-jp>"),
            Some("KOI8-R")
        );
    }

    #[test]
    fn decoding() {
        let c = detect(b"<p>\xcf\xf0\xe8\xe2\xe5\xf2</p>", Some("windows-1251"));
        assert_eq!(
            decode(b"<p>\xcf\xf0\xe8\xe2\xe5\xf2</p>", &c).0,
            "<p>Привет</p>"
        );
        let body = b"\xef\xbb\xbfok";
        let c = detect(body, None);
        assert_eq!(decode(body, &c), (Cow::Borrowed("ok"), false));
        let c = detect(b"a\xffb", Some("utf-8"));
        assert_eq!(
            decode(b"a\xffb", &c),
            (Cow::Owned("a\u{fffd}b".into()), true)
        );
    }

    proptest! {
        #[test]
        fn never_panics(body in proptest::collection::vec(any::<u8>(), 0..2048), ct in "[ -~]{0,60}") {
            let cs = content_type_charset(ct.as_bytes());
            let c = detect(&body, cs.as_deref());
            let _ = decode(&body, &c);
        }

        #[test]
        fn meta_shapes_never_panic(s in "(<|>|meta|charset|=|\"|'|/|-|!| |content|http-equiv|utf-8|[a-z]){0,80}") {
            let _ = prescan(s.as_bytes());
        }
    }
}
