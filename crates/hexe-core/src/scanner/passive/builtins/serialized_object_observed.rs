//! `serialized-object-observed` (SR8 record
//! `docs/design/scanner/checks/serialized-object-observed.md`; info ·
//! certain, key host + place + name + format): a cookie, request parameter
//! or hidden form field whose value is an object serialized in a language's
//! native format. The server probably reads it back, so it is a lead for a
//! deserialization review, not a vulnerability by itself.
//!
//! A value is recognised by the structure its format documents (stream
//! magic and version **and** a valid first element, declared lengths that
//! add up), never by a base64 prefix, so random and encrypted values stay
//! quiet. The value is never recorded.

use base64::Engine as _;

use crate::findings::Severity;
use crate::http::{HttpMessage, Span};
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::{markup, Native};

/// The most bytes of one value that are decoded.
const MAX_VALUE: usize = 64 * 1024;
/// The most fields read per place (cookies, parameters, hidden inputs).
const MAX_FIELDS: usize = 256;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "serialized-object-observed",
        "Serialized object held by the client",
        judge,
    )
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let mut out = Vec::new();
    let req = input.request;
    for c in req.cookies().iter().take(MAX_FIELDS) {
        if let Some(v) = c.pair.value {
            let name = req.span_bytes(c.pair.name);
            let line = req
                .headers()
                .get(c.header_index)
                .map_or(c.pair.span, |h| h.line);
            let found = recognise(&util::percent_decode(req.span_bytes(v)));
            push(&mut out, "cookie", name, FindingSide::Request, line, found);
        }
    }
    params(&mut out, req);
    let Some(resp) = input.response else {
        return out;
    };
    for c in util::set_cookies(resp).iter().take(MAX_FIELDS) {
        if !c.is_deletion() {
            let found = recognise(&util::percent_decode(c.value.as_bytes()));
            let name = c.name.as_bytes();
            push(
                &mut out,
                "cookie",
                name,
                FindingSide::Response,
                c.line,
                found,
            );
        }
    }
    if util::is_html(resp) {
        let (body, base) = util::body(resp);
        for h in markup::hidden_inputs(body, MAX_FIELDS) {
            let found = recognise(&markup::unescape(h.value));
            let span = Span::new(base + h.range.0, base + h.range.1);
            push(
                &mut out,
                "hidden field",
                h.name,
                FindingSide::Response,
                span,
                found,
            );
        }
    }
    out
}

/// The query and body parameters.
fn params(out: &mut Vec<PassiveHit>, req: &HttpMessage) {
    let all = req
        .query_params()
        .iter()
        .take(MAX_FIELDS)
        .chain(req.body_params().iter().take(MAX_FIELDS));
    for p in all {
        if let Some(v) = p.value {
            let name = util::percent_decode(req.span_bytes(p.name));
            let found = recognise(&util::percent_decode(req.span_bytes(v)));
            push(out, "parameter", &name, FindingSide::Request, p.span, found);
        }
    }
}

fn push(
    out: &mut Vec<PassiveHit>,
    place: &str,
    name: &[u8],
    side: FindingSide,
    span: Span,
    found: Option<Found>,
) {
    let Some(f) = found else {
        return;
    };
    let name = String::from_utf8_lossy(name);
    let format = f.format;
    let signed = if f.signed {
        " A signature-like suffix follows it, so tampering may be detected; that depends on the key staying secret."
    } else {
        ""
    };
    out.push(
        PassiveHit::new(
            format!("Serialized object in {place} `{name}` ({format})"),
            Severity::Info,
            0.9,
        )
        .detail(format!(
            "The {place} `{name}` holds a {format}. If the server deserializes it without checking its integrity first, a client can hand it objects of its own.{signed} The value is not recorded."
        ))
        .span(side, span)
        .item(format!("{place}:{name}:{format}")),
    );
}

/// A recognised value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Found {
    format: &'static str,
    /// The value carries a `--<hex digest>` or `:<suffix>` after its base64.
    signed: bool,
}

/// The format of an already URL-decoded `value`: as is, hex or base64.
fn recognise(value: &[u8]) -> Option<Found> {
    // Shorter than any format's smallest useful document.
    if value.len() < 6 {
        return None;
    }
    let plain = |format| Found {
        format,
        signed: false,
    };
    if php(value) {
        return Some(plain(PHP));
    }
    let whole = value.len() <= MAX_VALUE;
    let head = &value[..value.len().min(MAX_VALUE)];
    if let Some(format) = binary(head, whole) {
        return Some(plain(format));
    }
    if head.len() >= 10 && head[..8].eq_ignore_ascii_case(b"aced0005") {
        let tc = std::str::from_utf8(&head[8..10]).ok()?;
        return u8::from_str_radix(tc, 16)
            .is_ok_and(java_element)
            .then(|| plain(JAVA));
    }
    let (text, signed) = unsigned(head);
    let decoded = decode(text)?;
    let format = if php(&decoded) {
        PHP
    } else {
        binary(&decoded, whole)?
    };
    Some(Found { format, signed })
}

/// `value` without a trailing signature: `--` and a hex digest, or anything
/// after a `:` (neither is base64).
fn unsigned(value: &[u8]) -> (&[u8], bool) {
    if let Some(i) = memchr::memmem::rfind(value, b"--") {
        let sig = &value[i + 2..];
        if sig.len() >= 32 && sig.iter().all(u8::is_ascii_hexdigit) {
            return (&value[..i], true);
        }
    }
    match value.iter().position(|b| *b == b':') {
        Some(i) => (&value[..i], true),
        None => (value, false),
    }
}

/// Base64 in either alphabet, padded or not, with `+` possibly read as a
/// space. A value cut at [`MAX_VALUE`] decodes up to its last whole group.
fn decode(text: &[u8]) -> Option<Vec<u8>> {
    let end = text.iter().rposition(|b| *b != b'=').map_or(0, |i| i + 1);
    let mut s: Vec<u8> = text[..end]
        .iter()
        .map(|b| match b {
            b'-' | b' ' => b'+',
            b'_' => b'/',
            b => *b,
        })
        .collect();
    if text.len() >= MAX_VALUE {
        s.truncate(s.len() / 4 * 4);
    }
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(s)
        .ok()
}

const JAVA: &str = "Java serialization stream";
const NRBF: &str = ".NET binary formatter stream";
const PHP: &str = "PHP serialized value";
const PICKLE: &str = "Python pickle";
const RUBY: &str = "Ruby Marshal dump";

/// The binary format `b` is in. `whole`: `b` is not cut, so its end counts.
fn binary(b: &[u8], whole: bool) -> Option<&'static str> {
    if b.starts_with(&[0xAC, 0xED, 0x00, 0x05]) && b.get(4).copied().is_some_and(java_element) {
        Some(JAVA)
    } else if nrbf(b) {
        Some(NRBF)
    } else if ruby(b) {
        Some(RUBY)
    } else if whole && pickle(b) {
        Some(PICKLE)
    } else {
        None
    }
}

/// A type code of the Java Object Serialization Stream Protocol
/// (`TC_BASE` 0x70 to `TC_MAX` 0x7E).
fn java_element(b: u8) -> bool {
    (0x70..=0x7E).contains(&b)
}

/// MS-NRBF: a SerializationHeaderRecord (type 0, a root id, header id −1 or
/// 0, version 1.0) followed by another record type (1 to 22).
fn nrbf(b: &[u8]) -> bool {
    let word = |i: usize| b.get(i..i + 4);
    b.first() == Some(&0)
        && word(1).is_some_and(|w| w != [0; 4])
        && word(5).is_some_and(|w| w == [0xFF; 4] || w == [0; 4])
        && word(9) == Some(&[1, 0, 0, 0][..])
        && word(13) == Some(&[0; 4][..])
        && b.get(17).is_some_and(|t| (1..=22).contains(t))
}

/// PHP `serialize()` of an object or array whose declared lengths agree
/// with what follows.
fn php(b: &[u8]) -> bool {
    fn number(b: &[u8]) -> Option<(usize, &[u8])> {
        let n = b.iter().take(8).take_while(|c| c.is_ascii_digit()).count();
        let v = std::str::from_utf8(&b[..n]).ok()?.parse().ok()?;
        Some((v, b[n..].strip_prefix(b":")?))
    }
    fn object(b: &[u8]) -> Option<bool> {
        let (len, rest) = number(b)?;
        let rest = rest.strip_prefix(b"\"")?;
        let name = rest.get(..len).filter(|n| !n.is_empty())?;
        let named = name
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'\\') || *c >= 0x80);
        let (_, body) = number(rest[len..].strip_prefix(b"\":")?)?;
        Some(named && body.starts_with(b"{") && body.ends_with(b"}"))
    }
    fn array(b: &[u8]) -> Option<bool> {
        let (n, rest) = number(b)?;
        let body = rest.strip_prefix(b"{")?.strip_suffix(b"}")?;
        Some(if n == 0 {
            body.is_empty()
        } else {
            body.starts_with(b"i:") || body.starts_with(b"s:")
        })
    }
    let b = b.trim_ascii();
    match b.get(..2) {
        Some(b"O:" | b"C:") => object(&b[2..]).unwrap_or(false),
        Some(b"a:") => array(&b[2..]).unwrap_or(false),
        _ => false,
    }
}

/// Python pickle, protocol 2 to 5: `PROTO`, then a `FRAME` whose length fits
/// (4 and 5) or an opcode that starts a value (2 and 3), and `STOP` last.
fn pickle(b: &[u8]) -> bool {
    if b.len() < 6 || b[0] != 0x80 || b[b.len() - 1] != b'.' {
        return false;
    }
    match b[1] {
        2 | 3 => matches!(
            b[2],
            b'}' | b']' | b')' | b'(' | b'c' | b'X' | b'U' | b'K' | b'M' | b'J' | b'G' | b'C'
        ),
        4 | 5 => {
            let len = b
                .get(3..11)
                .and_then(|w| w.try_into().ok())
                .map(u64::from_le_bytes);
            b[2] == 0x95
                && len
                    .and_then(|l| usize::try_from(l).ok())
                    .is_some_and(|l| l >= 4 && l <= b.len() - 11)
        }
        _ => false,
    }
}

/// Ruby `Marshal.dump`, format 4.8, of a hash, array, object or string whose
/// first element is well formed.
fn ruby(b: &[u8]) -> bool {
    /// A one-byte positive Fixnum (n + 5).
    fn small(b: Option<&u8>) -> Option<usize> {
        b.filter(|b| (6..=0x7F).contains(*b))
            .map(|b| usize::from(*b) - 5)
    }
    let Some(rest) = b.strip_prefix(&[4, 8]) else {
        return false;
    };
    let class = |at: usize| {
        small(rest.get(at))
            .and_then(|n| rest.get(at + 1..at + 1 + n))
            .is_some_and(|n| {
                n[0].is_ascii_uppercase()
                    && n.iter()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b':'))
            })
    };
    match rest {
        [b'{' | b'[', n, first, ..] => {
            small(Some(n)).is_some()
                && matches!(
                    first,
                    b':' | b'I' | b'"' | b'i' | b'{' | b'[' | b'o' | b'0' | b'T' | b'F'
                )
                && rest.len() > 4
        }
        [b'o' | b'U' | b'u', b':', ..] => class(2),
        [b'I', b'"', ..] => small(rest.get(2)).is_some_and(|n| rest.len() > 3 + n),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(b: &[u8]) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .encode(b)
            .into_bytes()
    }

    fn format(v: &[u8]) -> Option<&'static str> {
        recognise(v).map(|f| f.format)
    }

    #[test]
    fn each_format_is_recognised_by_its_structure() {
        // A one-character Java string, an empty .NET object graph header.
        let java = [0xAC, 0xED, 0, 5, 0x74, 0, 1, b'x'];
        assert_eq!(format(&b64(&java)), Some(JAVA));
        assert_eq!(format(b"aced0005740001780a"), Some(JAVA));
        let mut net = vec![
            0, 1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 0, 0, 0, 0,
        ];
        net.push(0x0C);
        assert_eq!(format(&b64(&net)), Some(NRBF));
        assert_eq!(format(b"O:4:\"Cart\":1:{s:1:\"n\";i:2;}"), Some(PHP));
        assert_eq!(format(b"a:1:{s:4:\"lang\";s:2:\"en\";}"), Some(PHP));
        // Python: {'a': 1} in protocol 2 and [1, 2] in protocol 4.
        assert_eq!(
            format(&b64(b"\x80\x02}q\x00X\x01\x00\x00\x00aq\x01K\x01s.")),
            Some(PICKLE)
        );
        assert_eq!(
            format(&b64(
                b"\x80\x04\x95\x09\x00\x00\x00\x00\x00\x00\x00]\x94(K\x01K\x02e."
            )),
            Some(PICKLE)
        );
        // Ruby: {a: 1}.
        assert_eq!(format(&b64(b"\x04\x08{\x06:\x06ai\x06")), Some(RUBY));
    }

    #[test]
    fn a_signed_value_says_so() {
        let mut v = b64(b"\x04\x08{\x06:\x06ai\x06");
        v.extend_from_slice(b"--0123456789abcdef0123456789abcdef01234567");
        assert_eq!(
            recognise(&v),
            Some(Found {
                format: RUBY,
                signed: true
            })
        );
    }

    #[test]
    fn near_misses_are_not_recognised() {
        for v in [
            // Magic without a valid element; prefix-only look-alikes.
            &b64(&[0xAC, 0xED, 0, 5, 0x10, 0, 0, 0])[..],
            b"rO0AB",
            b"O:4:\"Shopping\":1:{}",
            b"a:b:c:d",
            b"a:2:nothing",
            b"s:5:\"hello\";",
            // LosFormatter output is `viewstate-without-mac`'s.
            &b64(&[0xFF, 0x01, 0x0F, 0x64, 0x64]),
            // JSON, a JWT-like and a random value.
            b"eyJ0aGVtZSI6ImxpZ2h0In0=",
            b"q8Xz1LmN0pR4sT7vW2yA5bC9dE3fG6hJ",
            // A pickle whose frame is longer than the value.
            &b64(b"\x80\x04\x95\xFF\x00\x00\x00\x00\x00\x00\x00]\x94."),
        ] {
            assert_eq!(recognise(v), None, "{}", String::from_utf8_lossy(v));
        }
    }

    /// Random values, the shape session ids and encrypted cookies have, are
    /// not recognised: 200,000 of 24 to 87 bytes, fixed seed.
    #[test]
    fn random_values_are_quiet() {
        let mut x = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = || {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        for _ in 0..200_000 {
            let len = 24 + usize::try_from(next() % 64).unwrap_or(0);
            let raw: Vec<u8> = (0..len).map(|_| next().to_le_bytes()[5]).collect();
            assert_eq!(recognise(&b64(&raw)), None, "{raw:02x?}");
        }
    }

    proptest::proptest! {
        #[test]
        fn arbitrary_values_do_not_panic(
            pre in 0usize..8,
            tail in proptest::collection::vec(proptest::num::u8::ANY, 0..80),
        ) {
            let prefixes: [&[u8]; 8] = [
                b"", b"\xAC\xED\x00\x05", b"\x80\x04\x95", b"\x04\x08{", b"\x04\x08o:",
                b"O:9999999:\"", b"a:1:{", b"\x04\x08I\"",
            ];
            let mut v = prefixes[pre].to_vec();
            v.extend_from_slice(&tail);
            let _ = recognise(&v);
            let _ = recognise(&b64(&v));
        }
    }
}
