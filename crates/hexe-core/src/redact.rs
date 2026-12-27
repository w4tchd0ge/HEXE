//! Redaction of credentials in captured HTTP messages, shared by the
//! findings export (V5) and the job runner's secret heuristics (S4); the
//! Coven send path (CO5) builds on it.
//!
//! [`redact_headers`] works on a *copy* of the raw bytes: the values of the
//! named headers in the message head (`Authorization: Bearer x` →
//! `Authorization: «redacted»`, folded continuation lines included) are
//! replaced, everything else is kept byte for byte. The body is never
//! touched, so `Content-Length` stays right. Because a value and its
//! replacement differ in length, the result can map byte ranges of the
//! original (highlights) onto the copy ([`Redacted::map_range`]); a range
//! touching a replaced value has no counterpart and is dropped by callers.
//!
//! Parsing is deliberately lenient (traffic is hostile): lines end at `\n`
//! (a `\r` before it is kept), the head ends at the first empty line or at
//! the end of the bytes (a message recorded cut short), and a line without
//! a `:` is left alone.

use std::ops::Range;

use bytes::Bytes;

mod text;

pub use text::redact_text;

/// What replaces a redacted value.
pub const REDACTED: &str = "«redacted»";

/// Request headers whose value is a credential (also matched in command
/// arguments by the job runner, S4).
pub const SECRET_HEADERS: [&str; 6] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "x-api-key",
    "api-key",
    "x-auth-token",
];

/// Whether a header name (as written in a command argument or a joined
/// command line: quotes and spaces around it ignored) names a credential:
/// one of [`SECRET_HEADERS`], or an HTTP token holding a credential-like
/// part (`X-Session-Token`, `Private-Token`, `X-Access-Key`; the nmap
/// script-argument fragments, [`crate::jobs::nse_secret_key`]). The one
/// rule shared by the job masking (S4, QA-351) and ffuf imports (L8,
/// QA-350).
pub fn secret_header_name(name: &str) -> bool {
    // Quotes around it, backslash-escaped too (`\"X-Auth-Token\"`, QA-401).
    let n = name.trim().trim_matches(['\'', '"', '\\']).trim();
    // An HTTP token (RFC 9110): no URL (`https://…`) or path reads as one.
    let token = !n.is_empty()
        && n.len() <= 64
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    SECRET_HEADERS.iter().any(|h| n.eq_ignore_ascii_case(h))
        || (token && crate::jobs::nse_secret_key(n))
}

/// A secret value masked for display (a scanner issue's title): its first
/// four characters, then [`REDACTED`] — enough to recognise a key's kind,
/// never enough to use it. A value of eight characters or fewer is
/// replaced whole.
pub fn mask_secret(value: &str) -> String {
    let n = value.chars().count();
    if n <= 8 {
        return REDACTED.to_owned();
    }
    let head: String = value.chars().take(4).collect();
    format!("{head}{REDACTED}")
}

/// Headers an export redacts by default: [`SECRET_HEADERS`] and the
/// response's `Set-Cookie`.
pub const DEFAULT_HEADERS: [&str; 7] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "api-key",
    "x-auth-token",
];

/// One replaced value: `old` bytes of the original at `at`, now
/// `new_len` bytes long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Edit {
    at: usize,
    old: usize,
    new_len: usize,
}

/// A redacted copy of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    /// The bytes with the values replaced (the input itself when nothing
    /// matched).
    pub bytes: Bytes,
    edits: Vec<Edit>,
}

impl Redacted {
    /// How many values were replaced.
    pub fn count(&self) -> usize {
        self.edits.len()
    }

    /// Whether anything was replaced.
    pub fn changed(&self) -> bool {
        !self.edits.is_empty()
    }

    /// The range of the copy holding what `range` held in the original,
    /// or `None` when `range` touches a replaced value (or is reversed).
    pub fn map_range(&self, range: Range<u32>) -> Option<Range<u32>> {
        if range.start > range.end {
            return None;
        }
        let (start, end) = (range.start as usize, range.end as usize);
        let mut shift: i64 = 0;
        for e in &self.edits {
            let e_end = e.at + e.old;
            if e_end <= start {
                shift += e.new_len as i64 - e.old as i64;
            } else if e.at >= end {
                break;
            } else {
                return None;
            }
        }
        let map = |p: usize| u32::try_from(p as i64 + shift).ok();
        Some(map(start)?..map(end)?)
    }
}

/// A copy of `raw` with the values of the headers named in `names`
/// (ASCII case-insensitive) replaced by [`REDACTED`].
pub fn redact_headers<S: AsRef<str>>(raw: &Bytes, names: &[S]) -> Redacted {
    let spans = secret_values(raw, names);
    if spans.is_empty() {
        return Redacted {
            bytes: raw.clone(),
            edits: Vec::new(),
        };
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut edits = Vec::with_capacity(spans.len());
    let mut from = 0;
    for span in spans {
        out.extend_from_slice(raw.get(from..span.start).unwrap_or_default());
        out.extend_from_slice(REDACTED.as_bytes());
        edits.push(Edit {
            at: span.start,
            old: span.len(),
            new_len: REDACTED.len(),
        });
        from = span.end;
    }
    out.extend_from_slice(raw.get(from..).unwrap_or_default());
    Redacted {
        bytes: Bytes::from(out),
        edits,
    }
}

/// The byte ranges of the named headers' values in `raw`'s head, in
/// order, non-overlapping and non-empty.
fn secret_values<S: AsRef<str>>(raw: &[u8], names: &[S]) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut pos = match raw.iter().position(|&b| b == b'\n') {
        Some(i) => i + 1,
        // The start line only: no headers.
        None => return spans,
    };
    // Whether the last header line was a secret one (its folded
    // continuation lines are secret too).
    let mut in_secret = false;
    while pos < raw.len() {
        let rest = raw.get(pos..).unwrap_or_default();
        let len = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        let line = rest.get(..len).unwrap_or_default();
        let content = line.strip_suffix(b"\r").unwrap_or(line);
        if content.is_empty() {
            break;
        }
        let folded = matches!(content.first(), Some(b' ' | b'\t'));
        if folded {
            if in_secret {
                let lead = content
                    .iter()
                    .take_while(|b| matches!(b, b' ' | b'\t'))
                    .count();
                if lead < content.len() {
                    spans.push(pos + lead..pos + content.len());
                }
            }
        } else {
            in_secret = false;
            if let Some(colon) = content.iter().position(|&b| b == b':') {
                let name = content.get(..colon).unwrap_or_default().trim_ascii();
                if names
                    .iter()
                    .any(|n| name.eq_ignore_ascii_case(n.as_ref().as_bytes()))
                {
                    in_secret = true;
                    let value = content.get(colon + 1..).unwrap_or_default();
                    let lead = value
                        .iter()
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
                    let start = pos + colon + 1 + lead;
                    let end = pos + content.len();
                    if start < end {
                        spans.push(start..end);
                    }
                }
            }
        }
        pos += len + 1;
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA-351: one credential-name rule for jobs and ffuf imports.
    #[test]
    fn secret_header_names() {
        for n in [
            "Authorization",
            " cookie ",
            "X-Session-Token",
            "Private-Token",
            "'X-Access-Key'",
            "x-csrf-token",
            "X-Api-Secret",
            // QA-401: backslash-escaped quotes.
            r#"\"X-Auth-Token\""#,
        ] {
            assert!(secret_header_name(n), "{n}");
        }
        for n in [
            "X-Trace",
            "Accept",
            "User-Agent",
            "https",
            "/tmp/keys",
            "a b token",
            "",
        ] {
            assert!(!secret_header_name(n), "{n}");
        }
    }

    fn redact(raw: &'static [u8]) -> Redacted {
        redact_headers(&Bytes::from_static(raw), &DEFAULT_HEADERS)
    }

    #[test]
    fn masks_credential_values_only() {
        let r = redact(
            b"GET / HTTP/1.1\r\nHost: a.test\r\nAuthorization: Bearer abc.def\r\n\
              cookie:sid=1; theme=dark\r\nX-Api-Key:  k1\r\nAccept: */*\r\n\r\n\
              Authorization: in the body stays",
        );
        assert_eq!(r.count(), 3);
        assert_eq!(
            std::str::from_utf8(&r.bytes).unwrap(),
            "GET / HTTP/1.1\r\nHost: a.test\r\nAuthorization: «redacted»\r\n\
             cookie:«redacted»\r\nX-Api-Key:  «redacted»\r\nAccept: */*\r\n\r\n\
             Authorization: in the body stays"
        );
    }

    #[test]
    fn set_cookie_folds_bare_lf_and_cut_heads() {
        let r = redact(b"HTTP/1.1 200 OK\nSet-Cookie: a=1\n  ; Path=/\nX: y\n\nbody");
        assert_eq!(
            std::str::from_utf8(&r.bytes).unwrap(),
            "HTTP/1.1 200 OK\nSet-Cookie: «redacted»\n  «redacted»\nX: y\n\nbody"
        );
        // Recorded cut short inside the head: still masked.
        let cut = redact(b"GET / HTTP/1.1\r\nCookie: sid=secr");
        assert_eq!(
            &cut.bytes[..],
            "GET / HTTP/1.1\r\nCookie: «redacted»".as_bytes()
        );
        // Nothing to mask: the same bytes, no copy needed.
        let plain = redact(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n");
        assert!(!plain.changed());
        assert_eq!(&plain.bytes[..], b"GET / HTTP/1.1\r\nHost: a\r\n\r\n");
        // Empty values and start-line-only messages.
        assert!(!redact(b"GET / HTTP/1.1\r\nCookie:\r\n\r\n").changed());
        assert!(!redact(b"GET / HTTP/1.1").changed());
        assert!(!redact(b"").changed());
    }

    #[test]
    fn ranges_map_around_replaced_values() {
        let raw = b"GET / HTTP/1.1\r\nCookie: s=1\r\nX: abc\r\n\r\nbody";
        let r = redact(raw);
        let find = |hay: &[u8], needle: &[u8]| {
            hay.windows(needle.len()).position(|w| w == needle).unwrap() as u32
        };
        let before = 0..3; // GET
        assert_eq!(r.map_range(before.clone()), Some(before));
        let body = find(raw, b"body");
        let mapped = r.map_range(body..body + 4).unwrap();
        assert_eq!(
            &r.bytes[mapped.start as usize..mapped.end as usize],
            b"body"
        );
        let x = find(raw, b"abc");
        let m = r.map_range(x..x + 3).unwrap();
        assert_eq!(&r.bytes[m.start as usize..m.end as usize], b"abc");
        // Touching the cookie value: dropped.
        let v = find(raw, b"s=1");
        assert_eq!(r.map_range(v..v + 1), None);
        assert_eq!(r.map_range(v - 3..v + 10), None);
        let reversed = std::ops::Range { start: 5, end: 2 };
        assert_eq!(r.map_range(reversed), None);
    }

    /// QA V5: duplicate and case-variant headers, a space before the
    /// colon, many cookie pairs, HTTP/2-style lowercase names after
    /// pseudo-headers, binary values and folded lines are all masked; the
    /// pseudo-headers and binary non-secret headers are kept byte for byte.
    #[test]
    fn header_variants_are_all_masked() {
        let pairs: String = (0..500).map(|i| format!("k{i}=v{i}; ")).collect();
        let raw = format!(
            "GET / HTTP/2\r\n:authority: a.test\r\n:path: /?x=1\r\ncookie: a=1\r\n\
             cookie: b=2; c=3\r\nCOOKIE : {pairs}\r\nAuThOrIzAtIoN:\tBasic eA==\r\n\
             x-bin: \u{ff}\r\nproxy-authorization: one\r\n\ttwo\r\n three\r\n\r\nbody"
        );
        let mut raw = raw.into_bytes();
        // Binary bytes inside a secret value and in a plain one.
        raw.splice(
            14..14,
            b"authorization: \xff\xfe\x00tok\r\nx-raw: \x80\x81\r\n".to_vec(),
        );
        let r = redact_headers(&Bytes::from(raw.clone()), &DEFAULT_HEADERS);
        let out = r.bytes.to_vec();
        for secret in [
            &b"a=1"[..],
            b"b=2",
            b"k499=v499",
            b"eA==",
            b"\xff\xfe\x00tok",
            b"one",
            b"two",
            b"three",
        ] {
            assert!(
                !out.windows(secret.len()).any(|w| w == secret),
                "{:?} left",
                String::from_utf8_lossy(secret)
            );
        }
        for kept in [
            &b":authority: a.test\r\n"[..],
            b":path: /?x=1\r\n",
            b"x-raw: \x80\x81\r\n",
            b"\r\n\r\nbody",
        ] {
            assert!(out.windows(kept.len()).any(|w| w == kept));
        }
        assert_eq!(r.count(), 8);
        // Every original range outside the masked values maps in bounds
        // onto the same bytes.
        let raw_len = raw.len() as u32;
        for s in 0..raw_len {
            for e in [s + 1, (s + 7).min(raw_len)] {
                if let Some(m) = r.map_range(s..e) {
                    assert!(m.end as usize <= out.len());
                    assert_eq!(
                        &out[m.start as usize..m.end as usize],
                        &raw[s as usize..e as usize]
                    );
                }
            }
        }
    }

    proptest::proptest! {
        #[test]
        fn never_panics_and_maps_untouched_ranges(
            bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..256),
            a in 0u32..300,
            b in 0u32..300,
        ) {
            let raw = Bytes::from(bytes);
            let r = redact_headers(&raw, &DEFAULT_HEADERS);
            if let Some(m) = r.map_range(a.min(b)..a.max(b)) {
                let (s, e) = (a.min(b) as usize, a.max(b) as usize);
                if e <= raw.len() {
                    proptest::prop_assert_eq!(
                        r.bytes.get(m.start as usize..m.end as usize),
                        raw.get(s..e)
                    );
                }
            }
        }
    }
}
