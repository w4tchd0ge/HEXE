//! Helpers shared by the public-key operations: the input cap, typed
//! arguments, a whitespace-tolerant hex reader with input offsets, PEM block
//! framing (decoded by the `pem` crate), a capped text report with
//! cancellation, and escaping of untrusted text for a one-line field.

use std::fmt;

use serde_json::Value;

use x509_parser::objects::{oid2sn, oid_registry};
use x509_parser::oid_registry::Oid;

use crate::ops::{format_size, ArgSpec, Args, ArgsError, Capped, OpCx, OpError};

/// Largest input a parsing operation of this group reads (`x509-parse`,
/// `asn1-parse`, `pem-to-hex`); refused before any parse.
pub(super) const MAX_INPUT: usize = 1024 * 1024;

/// How much work passes between two cancellation checks.
const CHECK_EVERY: usize = 64 * 1024;

/// Validates the wire arguments against `specs` and returns them typed.
pub(super) fn typed(specs: &[ArgSpec<'_>], raw: &Value) -> Result<Args, ArgsError> {
    let args = Args::parse(specs, raw)?;
    if let Some(key) = args.missing() {
        return Err(ArgsError::Missing {
            key: key.to_owned(),
        });
    }
    Ok(args)
}

/// An [`OpError::Invalid`] at `offset` of the input.
pub(super) fn invalid(offset: usize, message: impl Into<String>) -> OpError {
    OpError::Invalid {
        offset,
        message: message.into(),
    }
}

/// Refuses an input over [`MAX_INPUT`] before anything parses it.
pub(super) fn check_input(input: &[u8]) -> Result<(), OpError> {
    if input.len() > MAX_INPUT {
        return Err(OpError::Refused(format!(
            "input is over {}; this operation parses at most that much",
            format_size(MAX_INPUT)
        )));
    }
    Ok(())
}

/// The value of one hex digit.
fn nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decodes hex digits (either case), skipping ASCII whitespace anywhere
/// (CyberChef strips `\s` first). Any other byte is an error at its offset;
/// an odd number of digits is an error at the end.
pub(super) fn decode_hex(input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
    let mut out = Vec::with_capacity(input.len() / 2);
    let mut high: Option<u8> = None;
    for (i, &b) in input.iter().enumerate() {
        if i % CHECK_EVERY == CHECK_EVERY - 1 {
            cx.check()?;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        let Some(v) = nibble(b) else {
            return Err(invalid(i, "not a hex digit"));
        };
        match high.take() {
            Some(h) => out.push(h << 4 | v),
            None => high = Some(v),
        }
    }
    if high.is_some() {
        return Err(invalid(input.len(), "odd number of hex digits"));
    }
    Ok(out)
}

/// The input offset of the hex digit pair that [`decode_hex`] turned into
/// output byte `index` (the end of the input when there is no such byte).
pub(super) fn hex_offset(input: &[u8], index: usize) -> usize {
    let mut digits = 0usize;
    let want = index.saturating_mul(2);
    for (i, &b) in input.iter().enumerate() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if digits == want {
            return i;
        }
        digits += 1;
    }
    input.len()
}

/// Lower-case hex of `bytes`, no separator.
pub(super) fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// An OID in dotted form; one with an arc over 64 bits is shown as its hex
/// encoding (big-number to decimal is quadratic on hostile input).
pub(super) fn dotted(oid: &Oid<'_>) -> String {
    match oid.iter() {
        Some(arcs) => arcs.map(|a| a.to_string()).collect::<Vec<_>>().join("."),
        None => format!("(oid {})", hex(oid.as_bytes())),
    }
}

/// An OID with its registered short name: `sha256WithRSAEncryption
/// (1.2.840.113549.1.1.11)`, or the dotted form alone.
pub(super) fn oid_name(oid: &Oid<'_>) -> String {
    match oid2sn(oid, oid_registry()) {
        Ok(sn) => format!("{sn} ({})", dotted(oid)),
        Err(_) => dotted(oid),
    }
}

/// One PEM block as framed in the input.
#[derive(Debug)]
pub(super) struct PemBlock {
    /// Its label (`CERTIFICATE`), between `-----BEGIN ` and `-----`.
    pub(super) label: String,
    /// Offset of its `-----BEGIN` in the input.
    pub(super) offset: usize,
    /// The decoded content.
    pub(super) contents: Vec<u8>,
}

/// Whether `label` is a PEM label in the sense of RFC 7468 §3: printable
/// ASCII other than `-`, with single spaces or hyphens between characters.
pub(super) fn is_label(label: &[u8]) -> bool {
    let char_ok = |b: u8| (0x21..=0x7e).contains(&b) && b != b'-';
    let (Some(&first), Some(&last)) = (label.first(), label.last()) else {
        return false;
    };
    if !char_ok(first) || !char_ok(last) {
        return false;
    }
    label
        .windows(2)
        .all(|w| matches!(w, [a, b] if char_ok(*a) || char_ok(*b)))
        && label.iter().all(|&b| char_ok(b) || b == b' ' || b == b'-')
}

/// Longest PEM label read (RFC 7468 sets none; real ones are a few words).
pub(super) const MAX_LABEL: usize = 128;

/// First position of `needle` (not empty) in `haystack` at or after `from`.
fn find_from(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let rest = haystack.get(from..)?;
    rest.windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// Longest message quoted from a third-party error.
const MAX_MESSAGE: usize = 120;

/// A third-party error message, escaped and shortened for an error line.
pub(super) fn short_message(message: impl fmt::Display) -> String {
    let text = message.to_string();
    let mut out = escape_line(&text);
    if out.len() > MAX_MESSAGE {
        let mut cut = MAX_MESSAGE;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("...");
    }
    out
}

/// Every PEM block in `input`, in order, the way CyberChef's "PEM to Hex"
/// frames them: each `-----BEGIN <label>-----` with a valid label must be
/// followed by `-----END <label>-----` (else an error naming the footer);
/// the block between them, headers included, is decoded by the `pem` crate.
/// A `-----BEGIN ` without a valid label is not a block and is passed over.
pub(super) fn pem_blocks(input: &[u8], cx: &OpCx<'_>) -> Result<Vec<PemBlock>, OpError> {
    const BEGIN: &[u8] = b"-----BEGIN ";
    const DASHES: &[u8] = b"-----";
    let mut blocks = Vec::new();
    let mut pos = 0;
    while let Some(start) = find_from(input, BEGIN, pos) {
        cx.check()?;
        let label_at = start + BEGIN.len();
        // A label is short: look for its closing dashes only that far.
        let window = input
            .get(
                ..label_at
                    .saturating_add(MAX_LABEL + DASHES.len())
                    .min(input.len()),
            )
            .unwrap_or_default();
        let Some(label_end) = find_from(window, DASHES, label_at) else {
            pos = label_at;
            continue;
        };
        let label = input.get(label_at..label_end).unwrap_or_default();
        if !is_label(label) {
            pos = label_at;
            continue;
        }
        let label = String::from_utf8_lossy(label).into_owned();
        let footer = format!("-----END {label}-----");
        let body_at = label_end + DASHES.len();
        let Some(footer_at) = find_from(input, footer.as_bytes(), body_at) else {
            return Err(invalid(
                start,
                format!("PEM footer '{}' not found", short_message(&footer)),
            ));
        };
        let end = footer_at + footer.len();
        let block = input.get(start..end).unwrap_or_default();
        let pem = pem::parse(block).map_err(|e| {
            invalid(
                start,
                format!(
                    "PEM block '{}': {}",
                    short_message(&label),
                    short_message(e)
                ),
            )
        })?;
        blocks.push(PemBlock {
            label,
            offset: start,
            contents: pem.into_contents(),
        });
        pos = end;
    }
    Ok(blocks)
}

/// Escapes untrusted text for one line of a report: control characters
/// (C0, DEL, C1) as `\xNN` or `\u{NNNN}`, the Unicode bidirectional controls
/// as `\u{NNNN}` (so a name cannot reorder the line it is shown on), and `\`
/// as `\\`. Everything else is kept.
pub(super) fn escape_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let bidi = matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if c == '\\' {
            out.push_str("\\\\");
        } else if c.is_ascii_control() {
            out.push_str(&format!("\\x{:02x}", u32::from(c)));
        } else if c.is_control() || bidi {
            out.push_str(&format!("\\u{{{:04x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// Bytes as text when they are UTF-8 (escaped), else as `\xNN` escapes for
/// the invalid bytes.
pub(super) fn escape_bytes(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.utf8_chunks() {
        out.push_str(&escape_line(chunk.valid()));
        for b in chunk.invalid() {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

/// A text report written under the run's output cap, checking the run for
/// cancellation at least every 64 KiB written.
#[derive(Debug)]
pub(super) struct Report<'a, 'b> {
    buf: Capped,
    limit: usize,
    cx: &'a OpCx<'b>,
    pending: usize,
}

impl<'a, 'b> Report<'a, 'b> {
    /// An empty report for `cx`.
    pub(super) fn new(cx: &'a OpCx<'b>, hint: usize) -> Self {
        Self::with_limit(cx, cx.limit, hint)
    }

    /// An empty report for `cx` that holds at most `limit` bytes (a part
    /// of a report, written aside and then appended or dropped).
    pub(super) fn with_limit(cx: &'a OpCx<'b>, limit: usize, hint: usize) -> Self {
        Self {
            buf: Capped::new(limit, hint),
            limit,
            cx,
            pending: 0,
        }
    }

    /// The run this report belongs to.
    pub(super) fn cx(&self) -> &'a OpCx<'b> {
        self.cx
    }

    /// How many more bytes fit.
    pub(super) fn room(&self) -> usize {
        self.limit.saturating_sub(self.buf.len())
    }

    /// Appends `text` (fails at the cap or when the run is stopped).
    pub(super) fn push(&mut self, text: &str) -> Result<(), OpError> {
        self.push_bytes(text.as_bytes())
    }

    /// Appends `bytes` (fails at the cap or when the run is stopped). The
    /// error names the run's cap, also for a part written aside.
    pub(super) fn push_bytes(&mut self, bytes: &[u8]) -> Result<(), OpError> {
        self.buf.push(bytes).map_err(|_| OpError::OutputTooLarge {
            limit: self.cx.limit,
        })?;
        self.pending = self.pending.saturating_add(bytes.len().max(1));
        if self.pending >= CHECK_EVERY {
            self.pending = 0;
            self.cx.check()?;
        }
        Ok(())
    }

    /// Appends `indent` spaces, `text` and a newline.
    pub(super) fn line(&mut self, indent: usize, text: &str) -> Result<(), OpError> {
        self.push(&" ".repeat(indent))?;
        self.push(text)?;
        self.push("\n")
    }

    /// The finished report.
    pub(super) fn finish(self) -> Vec<u8> {
        self.buf.into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_rfc7468() {
        for ok in ["CERTIFICATE", "X509 CRL", "RSA PRIVATE KEY", "A", "a-b"] {
            assert!(is_label(ok.as_bytes()), "{ok}");
        }
        for bad in ["", " A", "A ", "-A", "A-", "A  B", "A\nB", "A\u{e9}"] {
            assert!(!is_label(bad.as_bytes()), "{bad:?}");
        }
    }

    #[test]
    fn hex_offsets_skip_whitespace() {
        let input = b"30 0a\n  ff";
        assert_eq!(hex_offset(input, 0), 0);
        assert_eq!(hex_offset(input, 1), 3);
        assert_eq!(hex_offset(input, 2), 8);
        assert_eq!(hex_offset(input, 3), input.len());
    }

    #[test]
    fn escaping_keeps_a_field_on_one_line() {
        assert_eq!(
            escape_line("a\nb\\c\u{202e}d\u{85}"),
            "a\\x0ab\\\\c\\u{202e}d\\u{0085}"
        );
        assert_eq!(escape_bytes(b"ok\xff"), "ok\\xff");
    }
}
