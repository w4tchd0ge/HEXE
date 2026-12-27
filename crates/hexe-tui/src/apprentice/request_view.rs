//! What a pending Tier-2 request will send, readable before it is approved
//! (QA-2350, `docs/ux/apprentice.md` §4.3): the card's bounded preview
//! (start line, headers, the start of the body) and the whole request for
//! `[ View request ]`. Built from the raw bytes the confirm queue holds —
//! the bytes an approval names by digest — never from model text.
//!
//! Every byte goes through the escape model (`\xNN`, `\u{…}` for hidden
//! characters), so nothing in the request reaches the terminal raw. The
//! value of a credential header (`Authorization`, `Cookie`, …;
//! [`hexe_core::redact::secret_header_name`]) is masked by default
//! (`••• (18 B)`) and revealed only on the user's `[ Show values ]`.

use hexe_core::http::display::{DisplayOptions, Glyphs};
use hexe_core::http::Span;

use super::cards::{Row, Seg, Tone};

/// Header lines the card shows before `+N more headers`.
pub const CARD_HEADERS: usize = 10;
/// Body bytes the card shows before `… N more bytes`.
pub const CARD_BODY: usize = 240;
/// Bytes `[ View request ]` shows before `… N more bytes not shown`.
pub const VIEW_BYTES: usize = 256 * 1024;

/// `bytes` through the escape model as one string (no byte dropped).
pub fn escaped_bytes(bytes: &[u8]) -> String {
    Glyphs::new(
        bytes,
        Span::new(0, bytes.len()),
        0,
        DisplayOptions::default(),
    )
    .map(|g| g.text().to_string())
    .collect()
}

/// One header line of the head: name, raw value.
struct Header<'a> {
    name: &'a [u8],
    value: &'a [u8],
}

/// The request split leniently (hostile input never panics): the start
/// line, the header lines, the body.
struct Parts<'a> {
    start: &'a [u8],
    headers: Vec<Header<'a>>,
    /// Lines of the head that hold no `:` (kept, shown as they are).
    odd: Vec<&'a [u8]>,
    body: &'a [u8],
}

fn trim_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn parts(raw: &[u8]) -> Parts<'_> {
    // The head ends at the first empty line (CRLF or LF), else at the end.
    let mut head_end = raw.len();
    let mut body_start = raw.len();
    let mut i = 0;
    while i < raw.len() {
        let Some(nl) = raw[i..].iter().position(|b| *b == b'\n') else {
            break;
        };
        let line = trim_cr(&raw[i..i + nl]);
        if line.is_empty() && i > 0 {
            head_end = i;
            body_start = i + nl + 1;
            break;
        }
        i += nl + 1;
    }
    let head = &raw[..head_end];
    let mut lines = head.split(|b| *b == b'\n').map(trim_cr);
    let start = lines.next().unwrap_or_default();
    let mut headers = Vec::new();
    let mut odd = Vec::new();
    for l in lines.filter(|l| !l.is_empty()) {
        match l.iter().position(|b| *b == b':') {
            Some(c) => headers.push(Header {
                name: &l[..c],
                value: l[c + 1..].strip_prefix(b" ").unwrap_or(&l[c + 1..]),
            }),
            None => odd.push(l),
        }
    }
    Parts {
        start,
        headers,
        odd,
        body: raw.get(body_start..).unwrap_or_default(),
    }
}

fn secret(name: &[u8]) -> bool {
    std::str::from_utf8(name).is_ok_and(hexe_core::redact::secret_header_name)
}

/// Whether the request holds a credential header whose value is masked.
pub fn has_secrets(raw: &[u8]) -> bool {
    parts(raw).headers.iter().any(|h| secret(h.name))
}

/// `••• (18 B)`: a masked value, its length kept.
pub(crate) fn masked(value: &[u8]) -> String {
    masked_len(value.len())
}

/// [`masked`] for a value of `len` bytes.
pub(crate) fn masked_len(len: usize) -> String {
    format!("••• ({len} B)")
}

fn bytes_word(n: usize) -> &'static str {
    if n == 1 {
        "byte"
    } else {
        "bytes"
    }
}

/// The card's rows for `raw`: start line, at most [`CARD_HEADERS`] headers,
/// the first [`CARD_BODY`] body bytes and an honest `… N more bytes`.
pub fn card_rows(raw: &[u8], reveal: bool) -> Vec<Row> {
    let p = parts(raw);
    let mut rows = vec![Row::Line(vec![
        Seg::new("request  ", Tone::Muted),
        Seg::new(
            format!("{} B · exactly as it will be sent", raw.len()),
            Tone::Muted,
        ),
    ])];
    rows.push(Row::Line(vec![Seg::new(
        escaped_bytes(p.start),
        Tone::Bold,
    )]));
    let shown = p.headers.len().min(CARD_HEADERS);
    for h in p.headers.iter().take(shown) {
        let name = escaped_bytes(h.name);
        let value = if secret(h.name) && !reveal {
            Seg::new(masked(h.value), Tone::Muted)
        } else {
            Seg::new(escaped_bytes(h.value), Tone::Text)
        };
        rows.push(Row::Line(vec![
            Seg::new(format!("{name}: "), Tone::Muted),
            value,
        ]));
    }
    for l in p.odd.iter().take(2) {
        rows.push(Row::Line(vec![Seg::new(escaped_bytes(l), Tone::Warn)]));
    }
    let more = p.headers.len() - shown + p.odd.len().saturating_sub(2);
    if more > 0 {
        rows.push(Row::Line(vec![Seg::new(
            format!(
                "+{more} more header {} · View request shows all",
                if more == 1 { "line" } else { "lines" }
            ),
            Tone::Muted,
        )]));
    }
    if p.body.is_empty() {
        rows.push(Row::Line(vec![Seg::new("no body", Tone::Muted)]));
    } else {
        let cut = p.body.len().min(CARD_BODY);
        let head = p.body.get(..cut).unwrap_or_default();
        rows.push(Row::Para(Seg::new(escaped_bytes(head), Tone::Str)));
        let rest = p.body.len() - cut;
        if rest > 0 {
            rows.push(Row::Line(vec![Seg::new(
                format!("… {rest} more {}", bytes_word(rest)),
                Tone::Muted,
            )]));
        }
    }
    rows
}

/// The whole request for `[ View request ]`, one paragraph per line, every
/// byte escaped; credential values masked unless `reveal`. Past
/// [`VIEW_BYTES`] a last line says how many bytes are not shown.
pub fn full_lines(raw: &[u8], reveal: bool) -> Vec<String> {
    let cut = raw.len().min(VIEW_BYTES);
    let shown = raw.get(..cut).unwrap_or_default();
    let p = parts(shown);
    let mut out = vec![escaped_bytes(p.start)];
    for h in &p.headers {
        let value = if secret(h.name) && !reveal {
            masked(h.value)
        } else {
            escaped_bytes(h.value)
        };
        out.push(format!("{}: {value}", escaped_bytes(h.name)));
    }
    out.extend(p.odd.iter().map(|l| escaped_bytes(l)));
    out.push(String::new());
    if !p.body.is_empty() {
        // Line by line so a long body wraps like the rest; the newline is
        // shown as the line break, every other byte escaped.
        for line in p.body.split(|b| *b == b'\n') {
            out.push(escaped_bytes(line));
        }
    }
    let rest = raw.len() - cut;
    if rest > 0 {
        out.push(format!(
            "… {rest} more {} not shown · Approve sends all of them",
            bytes_word(rest)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Line(s) => s.iter().map(|s| s.text.as_str()).collect::<String>(),
                Row::Para(s) => s.text.clone(),
                _ => String::new(),
            })
            .collect()
    }

    const REQ: &[u8] = b"POST /api/item HTTP/1.1\r\nHost: localhost:9443\r\nCookie: sid=s3cr3t-session\r\nContent-Type: application/json\r\nContent-Length: 27\r\n\r\n{\"qty\":-3,\"from\":\"model\"}\x1b[2J";

    #[test]
    fn the_card_shows_start_line_headers_body_and_masks_credentials() {
        let t = texts(&card_rows(REQ, false));
        assert!(t[0].contains(&format!("{} B", REQ.len())), "{t:?}");
        assert_eq!(t[1], "POST /api/item HTTP/1.1");
        assert!(t.contains(&"Host: localhost:9443".to_owned()), "{t:?}");
        assert!(t.contains(&"Cookie: ••• (18 B)".to_owned()), "{t:?}");
        assert!(!t.iter().any(|l| l.contains("s3cr3t")), "masked: {t:?}");
        // The body is shown, the escape byte escaped (never raw).
        let body = t.iter().find(|l| l.contains("qty")).expect("body");
        assert!(body.contains("\\x1B") || body.contains("\\x1b"), "{body}");
        assert!(!body.contains('\u{1b}'));
        // Revealed on request.
        let t = texts(&card_rows(REQ, true));
        assert!(
            t.contains(&"Cookie: sid=s3cr3t-session".to_owned()),
            "{t:?}"
        );
        assert!(has_secrets(REQ));
        assert!(!has_secrets(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n"));
    }

    #[test]
    fn a_long_body_and_many_headers_say_how_much_is_not_shown() {
        let mut req = b"POST / HTTP/1.1\r\n".to_vec();
        for i in 0..15 {
            req.extend_from_slice(format!("X-H{i}: v\r\n").as_bytes());
        }
        req.extend_from_slice(b"\r\n");
        req.extend(std::iter::repeat_n(b'a', 1000));
        let t = texts(&card_rows(&req, false));
        assert!(
            t.contains(&"+5 more header lines · View request shows all".to_owned()),
            "{t:?}"
        );
        assert!(t.contains(&"… 760 more bytes".to_owned()), "{t:?}");
        // The whole view shows every header and the body.
        let full = full_lines(&req, false);
        assert!(full.iter().any(|l| l == "X-H14: v"));
        assert!(full.iter().any(|l| l.len() == 1000));
    }

    #[test]
    fn hostile_requests_never_panic_and_stay_escaped() {
        for raw in [
            &b""[..],
            b"\n\n\n",
            b"GET",
            b"\xff\xfe:\xff\r\n\r\n\xff",
            b"A\r\n:\r\nB: \xe2\x80\xae\r\n",
        ] {
            let t = texts(&card_rows(raw, false));
            assert!(t.iter().all(|l| !l.contains('\u{202e}')), "{t:?}");
            let _ = full_lines(raw, true);
        }
        let big = vec![b'x'; VIEW_BYTES + 10];
        let full = full_lines(&big, false);
        assert!(full
            .last()
            .is_some_and(|l| l.starts_with("… 10 more bytes not shown")));
    }
}
