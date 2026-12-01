//! Evidence: pinned exchanges with highlighted byte ranges, notes,
//! attachments and job runs.
//!
//! Bytes are never referenced by history id alone: an exchange's request
//! and response are copied into the findings store as content-addressed
//! blobs ([`BlobRef`], SHA-256), so pruning history never breaks a finding.
//! Highlights are byte ranges into those copies (same model as insertion
//! points), validated non-empty, in bounds and non-overlapping per side.

use std::fmt;
use std::ops::Range;
use std::time::SystemTime;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::id::{EvidenceId, FindingId};
use super::model::{check_count, check_line, check_size, check_text, ts, ValidationError};
use super::{
    MAX_ATTACHMENT_BYTES, MAX_BLOB_BYTES, MAX_HIGHLIGHTS, MAX_HIGHLIGHT_NOTE_BYTES, MAX_LINE_BYTES,
    MAX_TEXT_BYTES,
};
use crate::history::HistoryId;
use crate::net::{Scheme, Target};

/// A content-addressed blob: SHA-256 of the bytes, and their length.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlobRef {
    /// SHA-256 of the bytes.
    pub sha256: [u8; 32],
    /// Length in bytes.
    pub len: u64,
}

impl BlobRef {
    /// The reference of `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        Self {
            sha256: Sha256::digest(bytes).into(),
            len: bytes.len() as u64,
        }
    }

    /// The hash as lowercase hex.
    pub fn hex(&self) -> String {
        self.sha256.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Parses 64 hex digits.
    pub fn parse_hex(s: &str) -> Option<[u8; 32]> {
        let raw = s.as_bytes();
        if raw.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (slot, [hi, lo]) in out.iter_mut().zip(raw.as_chunks::<2>().0) {
            let hi = char::from(*hi).to_digit(16)?;
            let lo = char::from(*lo).to_digit(16)?;
            *slot = u8::try_from(hi * 16 + lo).ok()?;
        }
        Some(out)
    }
}

impl fmt::Debug for BlobRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlobRef({}, {} bytes)", self.hex(), self.len)
    }
}

#[derive(Serialize, Deserialize)]
struct BlobWire {
    sha256: String,
    len: u64,
}

impl Serialize for BlobRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        BlobWire {
            sha256: self.hex(),
            len: self.len,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for BlobRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = BlobWire::deserialize(d)?;
        let sha256 = BlobRef::parse_hex(&w.sha256)
            .ok_or_else(|| serde::de::Error::custom("sha256 must be 64 hex digits"))?;
        Ok(Self { sha256, len: w.len })
    }
}

/// Which message of an exchange a highlight is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The request.
    Request,
    /// The response.
    Response,
}

/// A highlighted byte range in an exchange.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Highlight {
    /// Request or response.
    pub side: Side,
    /// Byte range into the raw message.
    pub range: Range<u32>,
    /// What it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Highlight {
    /// A highlight without a note.
    pub fn new(side: Side, range: Range<u32>) -> Self {
        Self {
            side,
            range,
            note: None,
        }
    }
}

/// Checks `highlights` against the message lengths: each range non-empty
/// and inside its message, no two on the same side overlapping.
pub fn validate_highlights(
    highlights: &[Highlight],
    request_len: u64,
    response_len: Option<u64>,
) -> Result<(), ValidationError> {
    check_count("highlights", highlights.len(), MAX_HIGHLIGHTS)?;
    let bad = |index, reason| ValidationError::Highlight { index, reason };
    for (index, h) in highlights.iter().enumerate() {
        if h.range.start >= h.range.end {
            return Err(bad(index, "the range is empty or reversed"));
        }
        let len = match h.side {
            Side::Request => request_len,
            Side::Response => response_len.ok_or(bad(index, "the exchange has no response"))?,
        };
        if u64::from(h.range.end) > len {
            return Err(bad(index, "the range ends past the message"));
        }
        if let Some(note) = &h.note {
            check_line("highlight note", note, MAX_HIGHLIGHT_NOTE_BYTES)?;
        }
    }
    let mut order: Vec<(Side, u32, u32, usize)> = highlights
        .iter()
        .enumerate()
        .map(|(i, h)| (h.side, h.range.start, h.range.end, i))
        .collect();
    order.sort_unstable();
    for pair in order.windows(2) {
        if let [a, b] = pair {
            if a.0 == b.0 && b.1 < a.2 {
                return Err(bad(a.3.max(b.3), "it overlaps another highlight"));
            }
        }
    }
    Ok(())
}

/// A pinned request/response pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exchange {
    /// The raw request.
    pub request: BlobRef,
    /// The raw response, if there was one.
    pub response: Option<BlobRef>,
    /// Where it was sent.
    #[serde(with = "target_serde")]
    pub target: Target,
    /// The history row it was copied from (provenance only; the row may
    /// be gone).
    #[serde(
        default,
        with = "history_serde",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_history: Option<HistoryId>,
    /// The request was recorded cut short (a streamed body past the
    /// proxy's buffer limit): the pinned bytes are not the whole message.
    #[serde(default, skip_serializing_if = "is_false")]
    pub request_truncated: bool,
    /// Same for the response.
    #[serde(default, skip_serializing_if = "is_false")]
    pub response_truncated: bool,
    /// Highlighted ranges.
    #[serde(default)]
    pub highlights: Vec<Highlight>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// What an evidence item holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EvidenceKind {
    /// A pinned exchange.
    Exchange(Exchange),
    /// Markdown text.
    Note {
        /// The text.
        text: String,
    },
    /// A file.
    Attachment {
        /// File name as given (display only; never used as a path).
        name: String,
        /// Media type sniffed from the bytes (never taken from the user).
        media_type: String,
        /// The bytes.
        blob: BlobRef,
    },
    /// A job record (Phase S), by id.
    JobRun {
        /// The job.
        job_id: String,
    },
}

impl EvidenceKind {
    /// Stored tag.
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Exchange(_) => "exchange",
            Self::Note { .. } => "note",
            Self::Attachment { .. } => "attachment",
            Self::JobRun { .. } => "job_run",
        }
    }

    /// The blobs it references (request before response).
    pub fn blobs(&self) -> Vec<BlobRef> {
        match self {
            Self::Exchange(x) => std::iter::once(x.request).chain(x.response).collect(),
            Self::Attachment { blob, .. } => vec![*blob],
            Self::Note { .. } | Self::JobRun { .. } => Vec::new(),
        }
    }
}

/// One evidence item of a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    /// Stable identity.
    pub id: EvidenceId,
    /// The finding it belongs to.
    pub finding: FindingId,
    /// The content.
    #[serde(flatten)]
    pub kind: EvidenceKind,
    /// A caption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// When it was added.
    #[serde(with = "ts")]
    pub created_at: SystemTime,
}

impl Evidence {
    /// Validates the parts that do not need the blob bytes.
    pub fn validate_meta(&self) -> Result<(), ValidationError> {
        if let Some(c) = &self.caption {
            check_line("caption", c, MAX_LINE_BYTES)?;
        }
        match &self.kind {
            EvidenceKind::Exchange(x) => {
                check_size("request", usize_len(x.request.len), MAX_BLOB_BYTES)?;
                if let Some(r) = x.response {
                    check_size("response", usize_len(r.len), MAX_BLOB_BYTES)?;
                }
                validate_target(&x.target)?;
                validate_highlights(&x.highlights, x.request.len, x.response.map(|r| r.len))
            }
            EvidenceKind::Note { text } => check_text("note", text),
            EvidenceKind::Attachment {
                name,
                media_type,
                blob,
            } => {
                check_size("attachment", usize_len(blob.len), MAX_ATTACHMENT_BYTES)?;
                validate_name(name)?;
                check_line("media type", media_type, 128)
            }
            EvidenceKind::JobRun { job_id } => check_line("job id", job_id, 128),
        }
    }
}

/// A `u64` length as `usize`, saturating (so it still fails the cap).
fn usize_len(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn validate_target(t: &Target) -> Result<(), ValidationError> {
    check_line("target host", &t.host, 255)?;
    if t.host.is_empty() {
        return Err(ValidationError::Empty("target host"));
    }
    if let Some(sni) = &t.sni_override {
        check_line("target SNI", sni, 255)?;
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), ValidationError> {
    check_line("attachment name", name, 255)?;
    if name.trim().is_empty() {
        return Err(ValidationError::Empty("attachment name"));
    }
    Ok(())
}

/// Evidence to add, with its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewEvidenceKind {
    /// An exchange; both messages are copied.
    Exchange {
        /// Raw request bytes.
        request: Bytes,
        /// Raw response bytes.
        response: Option<Bytes>,
        /// Where it was sent.
        target: Target,
        /// The history row it comes from, for provenance.
        source_history: Option<HistoryId>,
        /// The request bytes are a recorded prefix, not the whole message.
        request_truncated: bool,
        /// The response bytes are a recorded prefix.
        response_truncated: bool,
        /// Highlighted ranges.
        highlights: Vec<Highlight>,
    },
    /// A Markdown note.
    Note {
        /// The text.
        text: String,
    },
    /// A file; its media type is sniffed from `bytes`.
    Attachment {
        /// Display name.
        name: String,
        /// The content.
        bytes: Bytes,
    },
    /// A job record (Phase S).
    JobRun {
        /// The job.
        job_id: String,
    },
}

/// An evidence item to add ([`FindingsStore::add_evidence`]).
///
/// [`FindingsStore::add_evidence`]: super::FindingsStore::add_evidence
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvidence {
    /// The content.
    pub kind: NewEvidenceKind,
    /// A caption.
    pub caption: Option<String>,
}

impl NewEvidence {
    /// A note.
    pub fn note(text: impl Into<String>) -> Self {
        Self {
            kind: NewEvidenceKind::Note { text: text.into() },
            caption: None,
        }
    }

    /// An attachment.
    pub fn attachment(name: impl Into<String>, bytes: impl Into<Bytes>) -> Self {
        Self {
            kind: NewEvidenceKind::Attachment {
                name: name.into(),
                bytes: bytes.into(),
            },
            caption: None,
        }
    }

    /// The same item with an exchange's messages cut to [`MAX_BLOB_BYTES`]
    /// and marked truncated, for evidence pinned *from a tool* (a 50 MB
    /// download, an upload): the finding is recorded with an honest
    /// prefix instead of being refused. Highlights reaching past a cut are
    /// dropped. Anything else, and imports (which must round-trip exactly),
    /// keep the refusal in [`NewEvidence::prepare`].
    pub fn capped(mut self) -> Self {
        if let NewEvidenceKind::Exchange {
            request,
            response,
            request_truncated,
            response_truncated,
            highlights,
            ..
        } = &mut self.kind
        {
            let cut_request = request.len() > MAX_BLOB_BYTES;
            if cut_request {
                request.truncate(MAX_BLOB_BYTES);
                *request_truncated = true;
            }
            let mut cut_response = false;
            if let Some(r) = response.as_mut().filter(|r| r.len() > MAX_BLOB_BYTES) {
                r.truncate(MAX_BLOB_BYTES);
                *response_truncated = true;
                cut_response = true;
            }
            // Only highlights on a cut side can have lost their bytes.
            highlights.retain(|h| {
                let cut = match h.side {
                    Side::Request => cut_request,
                    Side::Response => cut_response,
                };
                !cut || usize::try_from(h.range.end).is_ok_and(|end| end <= MAX_BLOB_BYTES)
            });
        }
        self
    }

    /// Checks the caps and highlights, hashes the bytes, and splits the
    /// item into its stored form and the blobs to store.
    pub fn prepare(
        self,
        id: EvidenceId,
        finding: FindingId,
        created_at: SystemTime,
    ) -> Result<(Evidence, Vec<(BlobRef, Bytes)>), ValidationError> {
        // Sizes first: an oversize item is refused before any hashing.
        match &self.kind {
            NewEvidenceKind::Exchange {
                request, response, ..
            } => {
                check_size("request", request.len(), MAX_BLOB_BYTES)?;
                if let Some(r) = response {
                    check_size("response", r.len(), MAX_BLOB_BYTES)?;
                }
            }
            NewEvidenceKind::Attachment { bytes, .. } => {
                check_size("attachment", bytes.len(), MAX_ATTACHMENT_BYTES)?;
            }
            NewEvidenceKind::Note { text } => check_size("note", text.len(), MAX_TEXT_BYTES)?,
            NewEvidenceKind::JobRun { .. } => {}
        }
        let mut blobs = Vec::new();
        let kind = match self.kind {
            NewEvidenceKind::Exchange {
                request,
                response,
                target,
                source_history,
                request_truncated,
                response_truncated,
                highlights,
            } => {
                let req = BlobRef::of(&request);
                blobs.push((req, request));
                let resp = response.map(|r| {
                    let b = BlobRef::of(&r);
                    blobs.push((b, r));
                    b
                });
                EvidenceKind::Exchange(Exchange {
                    request: req,
                    response: resp,
                    target,
                    source_history,
                    request_truncated,
                    // No response bytes: nothing was cut short.
                    response_truncated: response_truncated && resp.is_some(),
                    highlights,
                })
            }
            NewEvidenceKind::Note { text } => EvidenceKind::Note { text },
            NewEvidenceKind::Attachment { name, bytes } => {
                let blob = BlobRef::of(&bytes);
                let media_type = sniff_media_type(&bytes).to_owned();
                blobs.push((blob, bytes));
                EvidenceKind::Attachment {
                    name: name.trim().to_owned(),
                    media_type,
                    blob,
                }
            }
            NewEvidenceKind::JobRun { job_id } => EvidenceKind::JobRun { job_id },
        };
        let evidence = Evidence {
            id,
            finding,
            kind,
            caption: self.caption,
            created_at,
        };
        evidence.validate_meta()?;
        Ok((evidence, blobs))
    }
}

/// The media type of `bytes` by their leading magic bytes; text that is
/// valid UTF-8 without NULs is `text/plain`, anything else
/// `application/octet-stream`.
pub fn sniff_media_type(bytes: &[u8]) -> &'static str {
    let sw = |m: &[u8]| bytes.starts_with(m);
    if sw(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if sw(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if sw(b"GIF87a") || sw(b"GIF89a") {
        "image/gif"
    } else if sw(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else if sw(b"BM") && bytes.len() >= 14 {
        "image/bmp"
    } else if sw(b"%PDF-") {
        "application/pdf"
    } else if sw(b"PK\x03\x04") || sw(b"PK\x05\x06") {
        "application/zip"
    } else if sw(&[0x1F, 0x8B]) {
        "application/gzip"
    } else if sw(b"7z\xBC\xAF\x27\x1C") {
        "application/x-7z-compressed"
    } else if sw(b"\x7FELF") {
        "application/x-executable"
    } else if sw(b"\xD4\xC3\xB2\xA1") || sw(b"\xA1\xB2\xC3\xD4") || sw(b"\x0A\x0D\x0D\x0A") {
        "application/vnd.tcpdump.pcap"
    } else if bytes.get(4..8) == Some(b"ftyp") {
        "video/mp4"
    } else if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        let head = bytes.get(..512).unwrap_or(bytes).trim_ascii_start();
        if head.starts_with(b"{") || head.starts_with(b"[") {
            "application/json"
        } else if head.starts_with(b"<svg") || head.starts_with(b"<?xml") && contains(head, b"<svg")
        {
            "image/svg+xml"
        } else {
            "text/plain"
        }
    } else {
        "application/octet-stream"
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// serde for [`Target`] (which core keeps serde-free).
mod target_serde {
    use super::{Scheme, Target};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Wire {
        scheme: String,
        host: String,
        port: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sni: Option<String>,
    }

    pub(super) fn serialize<S: Serializer>(t: &Target, s: S) -> Result<S::Ok, S::Error> {
        Wire {
            scheme: t.scheme.as_str().to_owned(),
            host: t.host.clone(),
            port: t.port,
            sni: t.sni_override.clone(),
        }
        .serialize(s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Target, D::Error> {
        let w = Wire::deserialize(d)?;
        let scheme = Scheme::from_bytes(w.scheme.as_bytes())
            .ok_or_else(|| serde::de::Error::custom("scheme must be http or https"))?;
        let mut t = Target::new(scheme, w.host, w.port);
        t.sni_override = w.sni;
        Ok(t)
    }
}

/// serde for an optional [`HistoryId`] (a plain number).
mod history_serde {
    use super::HistoryId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        id: &Option<HistoryId>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match id {
            Some(id) => s.serialize_some(&id.0),
            None => s.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<HistoryId>, D::Error> {
        Ok(Option::<i64>::deserialize(d)?.map(HistoryId))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(side: Side, r: Range<u32>) -> Highlight {
        Highlight::new(side, r)
    }

    #[test]
    fn highlights_in_bounds_and_disjoint() {
        use Side::{Request as Q, Response as R};
        assert!(validate_highlights(&[h(Q, 0..4), h(Q, 4..8), h(R, 0..8)], 8, Some(8)).is_ok());
        let err = |hs: &[Highlight], resp| validate_highlights(hs, 8, resp).unwrap_err();
        assert!(err(&[h(Q, 3..3)], None).to_string().contains("empty"));
        #[allow(clippy::reversed_empty_ranges)]
        let reversed = h(Q, 5..3);
        assert!(err(&[reversed], None).to_string().contains("empty"));
        assert!(err(&[h(Q, 0..9)], None).to_string().contains("past"));
        assert!(err(&[h(R, 0..1)], None).to_string().contains("no response"));
        assert_eq!(
            err(&[h(Q, 4..8), h(Q, 0..5)], None),
            ValidationError::Highlight {
                index: 1,
                reason: "it overlaps another highlight"
            }
        );
        assert!(validate_highlights(&[h(Q, 0..5), h(R, 0..5)], 8, Some(8)).is_ok());
        let many: Vec<_> = (0..=MAX_HIGHLIGHTS as u32)
            .map(|i| h(Q, i..i + 1))
            .collect();
        assert!(matches!(
            validate_highlights(&many, u64::MAX, None),
            Err(ValidationError::TooMany { .. })
        ));
    }

    #[test]
    fn sniffs_by_magic_not_name() {
        assert_eq!(sniff_media_type(b"\x89PNG\r\n\x1a\nrest"), "image/png");
        assert_eq!(sniff_media_type(b"%PDF-1.7"), "application/pdf");
        assert_eq!(sniff_media_type(b"PK\x03\x04"), "application/zip");
        assert_eq!(sniff_media_type(b"hello"), "text/plain");
        assert_eq!(sniff_media_type(b"  {\"a\":1}"), "application/json");
        assert_eq!(sniff_media_type(b"<svg xmlns=..."), "image/svg+xml");
        assert_eq!(sniff_media_type(b"a\0b"), "application/octet-stream");
        assert_eq!(sniff_media_type(b"\xff\xfe"), "application/octet-stream");
        assert_eq!(sniff_media_type(b""), "text/plain");
    }

    #[test]
    fn blob_ref_hex_round_trip() {
        let b = BlobRef::of(b"abc");
        assert_eq!(
            b.hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(BlobRef::parse_hex(&b.hex()), Some(b.sha256));
        assert_eq!(BlobRef::parse_hex(&b.hex().to_uppercase()), Some(b.sha256));
        assert_eq!(BlobRef::parse_hex("zz"), None);
        assert_eq!(BlobRef::parse_hex(&"g".repeat(64)), None);
        let json = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<BlobRef>(&json).unwrap(), b);
    }

    #[test]
    fn prepare_refuses_over_cap_without_truncating() {
        let id = EvidenceId::generate().unwrap();
        let f = FindingId::generate().unwrap();
        let big = Bytes::from(vec![0u8; MAX_ATTACHMENT_BYTES + 1]);
        let err = NewEvidence::attachment("x.bin", big)
            .prepare(id, f, SystemTime::now())
            .unwrap_err();
        assert!(matches!(
            err,
            ValidationError::TooLarge {
                what: "attachment",
                ..
            }
        ));
        let (ev, blobs) = NewEvidence::attachment(" shot.png ", &b"\x89PNG\r\n\x1a\n"[..])
            .prepare(id, f, SystemTime::now())
            .unwrap();
        assert_eq!(blobs.len(), 1);
        match ev.kind {
            EvidenceKind::Attachment {
                name, media_type, ..
            } => assert_eq!(
                (name.as_str(), media_type.as_str()),
                ("shot.png", "image/png")
            ),
            other => panic!("{other:?}"),
        }
    }

    /// QA-136: an exchange pinned from a tool over the blob cap is cut to
    /// it and marked truncated (not refused); highlights past the cut go,
    /// those before it and on the other side stay. Uncapped, it is refused.
    #[test]
    fn capped_exchanges_are_cut_and_marked() {
        let id = EvidenceId::generate().unwrap();
        let f = FindingId::generate().unwrap();
        let cap = u32::try_from(MAX_BLOB_BYTES).unwrap();
        let mut response = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        response.resize(MAX_BLOB_BYTES + 10, b'a');
        let item = || NewEvidence {
            kind: NewEvidenceKind::Exchange {
                request: Bytes::from_static(b"GET /big HTTP/1.1\r\n\r\n"),
                response: Some(Bytes::from(response.clone())),
                target: Target::new(Scheme::Https, "example.com", 443),
                source_history: None,
                request_truncated: false,
                response_truncated: false,
                highlights: vec![
                    h(Side::Request, 0..3),
                    h(Side::Response, 0..8),
                    h(Side::Response, cap - 2..cap + 2),
                ],
            },
            caption: None,
        };
        assert!(matches!(
            item().prepare(id, f, SystemTime::now()).unwrap_err(),
            ValidationError::TooLarge {
                what: "response",
                ..
            }
        ));
        let (ev, blobs) = item().capped().prepare(id, f, SystemTime::now()).unwrap();
        let EvidenceKind::Exchange(x) = ev.kind else {
            panic!("not an exchange");
        };
        assert!(x.response_truncated);
        assert!(!x.request_truncated, "the request fit");
        assert_eq!(x.response.map(|b| b.len), Some(MAX_BLOB_BYTES as u64));
        assert_eq!(
            x.highlights,
            vec![h(Side::Request, 0..3), h(Side::Response, 0..8)]
        );
        assert!(blobs.iter().all(|(_, b)| b.len() <= MAX_BLOB_BYTES));
        // Under the cap nothing changes.
        let small = NewEvidence::note("n");
        assert_eq!(small.clone().capped(), small);
    }

    #[test]
    fn evidence_serde_round_trip() {
        let (ev, _) = NewEvidence {
            kind: NewEvidenceKind::Exchange {
                request: Bytes::from_static(b"GET / HTTP/1.1\r\n\r\n"),
                response: Some(Bytes::from_static(b"HTTP/1.1 200 OK\r\n\r\n")),
                target: Target::new(Scheme::Https, "example.com", 443),
                source_history: Some(HistoryId(7)),
                request_truncated: false,
                response_truncated: true,
                highlights: vec![h(Side::Request, 0..3)],
            },
            caption: Some("proof".into()),
        }
        .prepare(
            EvidenceId::generate().unwrap(),
            FindingId::generate().unwrap(),
            SystemTime::UNIX_EPOCH,
        )
        .unwrap();
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains(r#""type":"exchange""#), "{json}");
        assert_eq!(serde_json::from_str::<Evidence>(&json).unwrap(), ev);
    }
}
