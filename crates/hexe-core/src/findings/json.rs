//! The `hexe.findings/v1` JSON document: findings, their evidence and
//! (optionally) the evidence bytes as base64.
//!
//! ```json
//! { "schema": "hexe.findings/v1",
//!   "exported_at": "2026-11-01T12:00:00Z",
//!   "findings": [ { "finding": { "id": "…", "seq": 1, "title": "…", … },
//!                   "evidence": [ { "id": "…", "type": "exchange", … } ] } ],
//!   "blobs": { "<sha256 hex>": "<base64>" } }
//! ```
//!
//! Reading ([`from_json`]) treats the document as hostile: a size cap, the
//! schema tag, every finding and evidence item validated as a store write
//! would be (caps, CVSS re-parsed and re-scored, highlights in bounds),
//! ids unique and consistent, and every blob checked against its hash.
//! Blobs may be absent (an export without evidence bytes). Unknown fields
//! are ignored so later minor versions stay readable.

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use base64::Engine as _;
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use super::evidence::{BlobRef, Evidence};
use super::model::{ts, Finding, ValidationError};
use super::{MAX_BLOB_BYTES, MAX_EVIDENCE_PER_FINDING};

/// The schema tag this build reads and writes.
pub const SCHEMA: &str = "hexe.findings/v1";
/// Largest document read (256 MiB). [`from_json`] on a buffer peaks at
/// about three times this (the text, the parsed document, the decoded
/// blobs); the import path streams ([`from_reader`]) and peaks at about
/// the document's size plus one blob.
pub const MAX_DOCUMENT_BYTES: usize = 256 << 20;
/// Most findings in one document.
pub const MAX_FINDINGS: usize = 100_000;

/// Findings with their evidence and the bytes it references.
#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    /// When it was written.
    pub exported_at: SystemTime,
    /// The findings.
    pub findings: Vec<BundledFinding>,
    /// Evidence bytes by SHA-256 (may be empty).
    pub blobs: BTreeMap<[u8; 32], Bytes>,
}

/// One finding and its evidence items, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundledFinding {
    /// The finding.
    pub finding: Finding,
    /// Its evidence, in the order of `finding.evidence`.
    pub evidence: Vec<Evidence>,
}

/// Why a document was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JsonError {
    /// Larger than [`MAX_DOCUMENT_BYTES`].
    #[error("document is too large ({0} bytes)")]
    TooLarge(usize),
    /// Not JSON of the expected shape (position only; no content).
    #[error("not a findings document ({category} at line {line} column {column})")]
    Syntax {
        /// Error class.
        category: &'static str,
        /// Line.
        line: usize,
        /// Column.
        column: usize,
    },
    /// JSON of the wrong shape (QA-164): which finding and field, if they
    /// could be found, and serde's reason (escaped and capped: it can
    /// quote the document).
    #[error("{}", data_text(*index, field.as_deref(), reason))]
    Data {
        /// The finding it is in.
        index: Option<usize>,
        /// The field's path inside it (`severity`, `origin.kind`).
        field: Option<String>,
        /// Why (`unknown variant "ultra", expected one of …`).
        reason: String,
    },
    /// Another schema or version.
    #[error("unsupported document schema (expected {SCHEMA})")]
    Schema,
    /// More than [`MAX_FINDINGS`].
    #[error("too many findings ({0})")]
    TooManyFindings(usize),
    /// A finding or evidence item failed validation.
    #[error("finding {index}: {source}")]
    Invalid {
        /// Position in the document.
        index: usize,
        /// Why.
        source: ValidationError,
    },
    /// Ids or references that do not agree.
    #[error("finding {index}: {reason}")]
    Inconsistent {
        /// Position in the document.
        index: usize,
        /// What disagrees.
        reason: &'static str,
    },
    /// A blob entry that is malformed, over the cap or fails its hash.
    #[error("blob {key} {reason}")]
    Blob {
        /// Its key, cut to 12 characters + `…` (QA-163: the reason stays
        /// readable).
        key: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// Writing failed (a bug).
    #[error("document could not be written")]
    Encode,
}

#[derive(Serialize, Deserialize)]
struct Document {
    schema: String,
    #[serde(with = "ts")]
    exported_at: SystemTime,
    findings: Vec<BundledFinding>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    blobs: BTreeMap<String, String>,
}

/// Just the schema tag, read before the rest.
#[derive(Deserialize)]
struct Head {
    schema: String,
}

/// Writes `bundle` as a pretty-printed `hexe.findings/v1` document.
pub fn to_json(bundle: &Bundle) -> Result<Vec<u8>, JsonError> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let doc = Document {
        schema: SCHEMA.to_owned(),
        exported_at: bundle.exported_at,
        findings: bundle.findings.clone(),
        blobs: bundle
            .blobs
            .iter()
            .map(|(hash, bytes)| (hex(hash), b64.encode(bytes)))
            .collect(),
    };
    serde_json::to_vec_pretty(&doc).map_err(|_| JsonError::Encode)
}

/// Reads and validates a `hexe.findings/v1` document (a UTF-8 BOM is
/// skipped, QA-164).
pub fn from_json(bytes: &[u8]) -> Result<Bundle, JsonError> {
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(JsonError::TooLarge(bytes.len()));
    }
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let head: Head = serde_json::from_slice(bytes).map_err(syntax)?;
    if head.schema != SCHEMA {
        return Err(JsonError::Schema);
    }
    let doc: Document = serde_json::from_slice(bytes).map_err(|e| {
        if e.classify() == serde_json::error::Category::Data {
            let tree = (bytes.len() <= LOCATE_MAX_BYTES)
                .then(|| serde_json::from_slice(bytes).ok())
                .flatten();
            locate(tree, &e)
        } else {
            syntax(e)
        }
    })?;
    validate(doc)
}

/// Largest document whose data error is located (QA, L4): [`locate`]
/// reads it as a `serde_json::Value` tree, which takes up to ~16× the
/// text (`[0,0,…]`), so a 256 MiB document with a bad field must not be
/// read that way. Bigger documents get serde's reason without the place.
const LOCATE_MAX_BYTES: usize = 8 << 20;

/// A UTF-8 byte-order mark (some editors save one; QA-164).
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Skips a UTF-8 BOM at the start of `r`.
fn skip_bom<R: std::io::BufRead>(r: &mut R) -> std::io::Result<()> {
    if r.fill_buf()?.starts_with(BOM) {
        r.consume(BOM.len());
    }
    Ok(())
}

/// A data error (QA-164) with the finding and field it is in, found by
/// reading `doc` (the document as a JSON tree, if it parses as one):
/// the first finding that does not decode on its own, and in it the path
/// of the value serde names (`unknown variant "ultra"`), else serde's
/// field (`missing field "x"`).
fn locate(doc: Option<serde_json::Value>, e: &serde_json::Error) -> JsonError {
    let reason = clean_reason(&e.to_string());
    let findings = doc
        .as_ref()
        .and_then(|d| d.get("findings"))
        .and_then(serde_json::Value::as_array);
    let Some(findings) = findings else {
        // Too big to locate (QA L4 Q1): serde's reason alone; a tree with
        // no `findings` list is not a findings document.
        let reason = match doc {
            Some(_) => format!("not a findings document: {reason}"),
            None => reason,
        };
        return JsonError::Data {
            index: None,
            field: None,
            reason,
        };
    };
    for (index, f) in findings.iter().enumerate() {
        let Err(fe) = BundledFinding::deserialize(f) else {
            continue;
        };
        let message = fe.to_string();
        let missing = message.starts_with("missing field `");
        let field = (!missing)
            .then(|| path_of_error(f, &message))
            .flatten()
            .or_else(|| quoted_value(&message).and_then(|v| path_of(f, v, String::new(), 0)))
            .or_else(|| {
                message
                    .strip_prefix("missing field `")
                    .and_then(|r| r.split_once('`'))
                    .map(|(name, _)| name.to_owned())
            });
        return JsonError::Data {
            index: Some(index),
            field: field.map(|p| crate::assets::validate::preview(&p, 60).to_string()),
            reason: clean_reason(&message),
        };
    }
    JsonError::Data {
        index: None,
        field: None,
        reason,
    }
}

/// Deepest node [`path_of_error`] looks at.
const LOCATE_DEPTH: usize = 16;
/// Most candidate values [`path_of_error`] tries.
const LOCATE_CANDIDATES: usize = 256;

/// One step of a path into a JSON tree.
#[derive(Debug, Clone)]
enum Seg {
    Key(String),
    Index(usize),
}

/// The path (`finding.title`, `finding.references[0].id`) of the value a
/// type error is about (QA-202): `message` is serde's first data error
/// decoding `f` as a [`BundledFinding`], `invalid type: null, expected a
/// string` or `invalid value: integer `-1`, expected u64`, which quotes
/// the value but not the field.
///
/// Every value in `f` that serde would describe that way is a candidate
/// (in document order); the culprit is the one that, replaced by a value
/// of another kind, gives `invalid type: <that kind>, expected <the same
/// thing>`. Another value equal to it (a legitimate `null`) either
/// decodes or fails with what *its* field expects. (Bisecting prefixes
/// does not work: a finding's flattened fields are decoded after the
/// others' missing-field checks.)
fn path_of_error(f: &serde_json::Value, message: &str) -> Option<String> {
    use serde_json::Value;
    let rest = message
        .strip_prefix("invalid type: ")
        .or_else(|| message.strip_prefix("invalid value: "))?;
    let mut candidates = Vec::new();
    collect_described(f, rest, &mut Vec::new(), 0, &mut candidates);
    for (path, expected) in &candidates {
        for sentinel in [
            Value::Bool(true),
            Value::Array(Vec::new()),
            Value::Object(serde_json::Map::new()),
        ] {
            let Some(desc) = describe(&sentinel) else {
                continue;
            };
            let mut copy = f.clone();
            let Some(slot) = node_at_mut(&mut copy, path) else {
                break;
            };
            *slot = sentinel;
            let want = format!("invalid type: {desc}, expected {expected}");
            if BundledFinding::deserialize(&copy)
                .err()
                .is_some_and(|e| e.to_string() == want)
            {
                return Some(path_text(path));
            }
        }
    }
    None
}

/// Pushes into `out` the path of every value in `v` that serde describes
/// as `rest` starts (`null, expected …`), with what follows `expected `.
fn collect_described(
    v: &serde_json::Value,
    rest: &str,
    at: &mut Vec<Seg>,
    depth: usize,
    out: &mut Vec<(Vec<Seg>, String)>,
) {
    use serde_json::Value;
    if depth > LOCATE_DEPTH || out.len() >= LOCATE_CANDIDATES {
        return;
    }
    if let Some(desc) = describe(v) {
        if let Some(expected) = rest
            .strip_prefix(desc.as_str())
            .and_then(|r| r.strip_prefix(", expected "))
        {
            out.push((at.clone(), expected.to_owned()));
        }
    }
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                at.push(Seg::Key(k.clone()));
                collect_described(x, rest, at, depth + 1, out);
                at.pop();
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                at.push(Seg::Index(i));
                collect_described(x, rest, at, depth + 1, out);
                at.pop();
            }
        }
        _ => {}
    }
}

/// How serde_json's errors describe `v` (`null`, `string "x"`, `integer
/// `-1``, `boolean `true``, `map`, `sequence`); `None` for a float, whose
/// spelling is not worth matching.
fn describe(v: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    Some(match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => format!("boolean `{b}`"),
        Value::Number(n) if n.is_i64() || n.is_u64() => format!("integer `{n}`"),
        Value::Number(_) => return None,
        Value::String(s) => format!("string {s:?}"),
        Value::Array(_) => "sequence".to_owned(),
        Value::Object(_) => "map".to_owned(),
    })
}

/// `path` as `finding.references[0].id`.
fn path_text(path: &[Seg]) -> String {
    let mut out = String::new();
    for seg in path {
        match seg {
            Seg::Key(k) if out.is_empty() => out.push_str(k),
            Seg::Key(k) => {
                out.push('.');
                out.push_str(k);
            }
            Seg::Index(i) => out.push_str(&format!("[{i}]")),
        }
    }
    out
}

/// The node at `path` in `v`, mutably.
fn node_at_mut<'a>(
    v: &'a mut serde_json::Value,
    path: &[Seg],
) -> Option<&'a mut serde_json::Value> {
    path.iter().try_fold(v, |v, seg| match seg {
        Seg::Key(k) => v.get_mut(k),
        Seg::Index(i) => v.get_mut(i),
    })
}

/// The value an `unknown variant` / `invalid value` message quotes.
fn quoted_value(message: &str) -> Option<&str> {
    if let Some(rest) = message.strip_prefix("unknown variant `") {
        return rest.split_once('`').map(|(v, _)| v);
    }
    if let Some(rest) = message.strip_prefix("invalid value: string \"") {
        return rest.split_once('"').map(|(v, _)| v);
    }
    None
}

/// The dotted path of the first string equal to `want` inside `v`
/// (`origin.kind`, `evidence[0].kind`), depth-limited. A best-effort
/// fallback only (QA Q2): when [`path_of_error`] cannot pin the culprit,
/// this may point at another field that happens to hold the same text, so
/// the located path is a hint, not a guarantee.
fn path_of(v: &serde_json::Value, want: &str, at: String, depth: usize) -> Option<String> {
    use serde_json::Value;
    if depth > 16 {
        return None;
    }
    match v {
        Value::String(s) if s == want => Some(at),
        Value::Object(m) => m.iter().find_map(|(k, x)| {
            let next = if at.is_empty() {
                k.clone()
            } else {
                format!("{at}.{k}")
            };
            path_of(x, want, next, depth + 1)
        }),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .find_map(|(i, x)| path_of(x, want, format!("{at}[{i}]"), depth + 1)),
        _ => None,
    }
}

/// serde's reason without its ` at line N column M` tail, escaped and
/// capped (it can quote the document).
fn clean_reason(message: &str) -> String {
    let text = match message.rfind(" at line ") {
        Some(at) => message.get(..at).unwrap_or(message),
        None => message,
    };
    // Backquotes read oddly in a dialog: plain quotes.
    let text = text.replace('`', "\"");
    // What the document said is capped; what serde expected (the valid
    // values, QA-202) is ours and kept whole.
    match text.split_once(", expected ") {
        Some((said, expected)) => format!(
            "{}, expected {}",
            crate::assets::validate::preview(said, 120),
            crate::assets::validate::preview(expected, 600)
        ),
        None => crate::assets::validate::preview(&text, 160).to_string(),
    }
}

/// The text of [`JsonError::Data`].
fn data_text(index: Option<usize>, field: Option<&str>, reason: &str) -> String {
    match (index, field) {
        (Some(i), Some(f)) => format!("finding {i}: {f}: {reason}"),
        (Some(i), None) => format!("finding {i}: {reason}"),
        (None, _) => reason.to_owned(),
    }
}

/// Reads and validates a document from `open()`'s reader, streaming: the
/// file is never held whole in memory (only the parsed document, then
/// its decoded blobs as their base64 text is dropped), so the peak is
/// about the document's size rather than three times it. `open` is
/// called twice (the schema tag is read first, then the document).
/// `limit`: the most bytes read; a reader that yields more is refused as
/// [`JsonError::TooLarge`].
pub fn from_reader<R: std::io::Read>(
    mut open: impl FnMut() -> std::io::Result<R>,
    limit: u64,
) -> Result<Bundle, JsonError> {
    let io = |_: std::io::Error| JsonError::Syntax {
        category: "io error",
        line: 0,
        column: 0,
    };
    let counted = |r: R| Counted {
        inner: std::io::Read::take(r, limit.saturating_add(1)),
        n: 0,
    };
    let mut head_reader = std::io::BufReader::new(counted(open().map_err(io)?));
    skip_bom(&mut head_reader).map_err(io)?;
    let head: Result<Head, _> = serde_json::from_reader(&mut head_reader);
    let over = |n: u64| JsonError::TooLarge(usize::try_from(n).unwrap_or(usize::MAX));
    if head_reader.get_ref().n > limit {
        return Err(over(head_reader.get_ref().n));
    }
    let head = head.map_err(syntax)?;
    if head.schema != SCHEMA {
        return Err(JsonError::Schema);
    }
    let mut reader = std::io::BufReader::new(counted(open().map_err(io)?));
    skip_bom(&mut reader).map_err(io)?;
    let doc: Result<Document, _> = serde_json::from_reader(&mut reader);
    if reader.get_ref().n > limit {
        return Err(over(reader.get_ref().n));
    }
    let doc = match doc {
        Ok(d) => d,
        // QA-164: a third read, only to say where a data error is.
        Err(e) if e.classify() == serde_json::error::Category::Data => {
            let tree = open().ok().and_then(|r| {
                // Bounded: a JSON tree can take many times the text.
                let cap = limit.min(LOCATE_MAX_BYTES as u64);
                let mut r = std::io::BufReader::new(std::io::Read::take(r, cap));
                skip_bom(&mut r).ok()?;
                serde_json::from_reader(r).ok()
            });
            return Err(locate(tree, &e));
        }
        Err(e) => return Err(syntax(e)),
    };
    validate(doc)
}

/// A reader that counts what it hands out.
struct Counted<R> {
    inner: R,
    n: u64,
}

impl<R: std::io::Read> std::io::Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.n += n as u64;
        Ok(n)
    }
}

/// The checks of [`from_json`] on a parsed document.
fn validate(doc: Document) -> Result<Bundle, JsonError> {
    if doc.findings.len() > MAX_FINDINGS {
        return Err(JsonError::TooManyFindings(doc.findings.len()));
    }
    let blobs = decode_blobs(doc.blobs)?;
    let mut finding_ids = BTreeSet::new();
    let mut seqs = BTreeSet::new();
    let mut evidence_ids = BTreeSet::new();
    let mut referenced = BTreeSet::new();
    for (index, b) in doc.findings.iter().enumerate() {
        let bad = |reason| JsonError::Inconsistent { index, reason };
        let invalid = |source| JsonError::Invalid { index, source };
        let f = &b.finding;
        f.draft.validate().map_err(invalid)?;
        if !finding_ids.insert(f.id) {
            return Err(bad("duplicate finding id"));
        }
        if !seqs.insert(f.seq) || f.seq == 0 {
            return Err(bad("duplicate or zero finding number"));
        }
        if b.evidence.len() > MAX_EVIDENCE_PER_FINDING {
            return Err(bad("too many evidence items"));
        }
        if f.evidence.len() != b.evidence.len()
            || f.evidence
                .iter()
                .zip(&b.evidence)
                .any(|(id, e)| *id != e.id)
        {
            return Err(bad("evidence list does not match the finding"));
        }
        for e in &b.evidence {
            if e.finding != f.id {
                return Err(bad("evidence belongs to another finding"));
            }
            if !evidence_ids.insert(e.id) {
                return Err(bad("duplicate evidence id"));
            }
            e.validate_meta().map_err(invalid)?;
            for r in e.kind.blobs() {
                referenced.insert(r.sha256);
                if let Some(bytes) = blobs.get(&r.sha256) {
                    if bytes.len() as u64 != r.len {
                        return Err(bad("evidence names a blob with another length"));
                    }
                }
            }
        }
    }
    // A blob no evidence names is either padding or content smuggled past
    // review; an importer would have nothing to count it against.
    if let Some(orphan) = blobs.keys().find(|h| !referenced.contains(*h)) {
        return Err(JsonError::Blob {
            key: short_key(&hex(orphan)),
            reason: "is not used by any evidence",
        });
    }
    Ok(Bundle {
        exported_at: doc.exported_at,
        findings: doc.findings,
        blobs,
    })
}

fn decode_blobs(raw: BTreeMap<String, String>) -> Result<BTreeMap<[u8; 32], Bytes>, JsonError> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut out = BTreeMap::new();
    for (key, value) in raw {
        let bad = |reason| JsonError::Blob {
            key: short_key(&key),
            reason,
        };
        let hash = BlobRef::parse_hex(&key).ok_or_else(|| bad("is not a SHA-256 key"))?;
        // Base64 is 4/3 of the bytes: refuse before decoding.
        if value.len() / 4 * 3 > MAX_BLOB_BYTES + 3 {
            return Err(bad(OVER_CAP));
        }
        let bytes = b64
            .decode(value.as_bytes())
            .map_err(|_| bad("is not base64"))?;
        if bytes.len() > MAX_BLOB_BYTES {
            return Err(bad(OVER_CAP));
        }
        if BlobRef::of(&bytes).sha256 != hash {
            return Err(bad("does not match its hash"));
        }
        out.insert(hash, Bytes::from(bytes));
    }
    Ok(out)
}

fn syntax(e: serde_json::Error) -> JsonError {
    JsonError::Syntax {
        category: match e.classify() {
            serde_json::error::Category::Io => "io error",
            serde_json::error::Category::Syntax => "syntax error",
            serde_json::error::Category::Data => "data error",
            serde_json::error::Category::Eof => "unexpected end",
        },
        line: e.line(),
        column: e.column(),
    }
}

/// Why a blob over [`MAX_BLOB_BYTES`] is refused (32 MiB, pinned by a test).
const OVER_CAP: &str = "is over 32 MiB";

/// Hex digits of a blob key named in an error.
const KEY_SHOWN: usize = 12;

/// A blob key as an error names it: its first [`KEY_SHOWN`] characters
/// and `…` when cut, so the reason after it stays readable (QA-163).
fn short_key(key: &str) -> String {
    let mut s: String = key.chars().take(KEY_SHOWN).collect();
    if key.chars().nth(KEY_SHOWN).is_some() {
        s.push('…');
    }
    s
}

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::findings::{
        Asset, Cvss4, EvidenceId, FindingDraft, FindingId, Highlight, NewEvidence, NewEvidenceKind,
        Origin, OriginKind, Reference, Side, Status,
    };
    use crate::history::HistoryId;
    use crate::net::{Scheme, Target};

    fn sample() -> Bundle {
        let at = UNIX_EPOCH + Duration::from_micros(1_790_000_000_123_456);
        let id = FindingId::generate_at(at).unwrap();
        let mut draft = FindingDraft::titled("Stored XSS in /profile bio");
        draft.status = Status::Confirmed;
        draft.cvss = Some(
            Cvss4::parse("CVSS:4.0/AV:N/AC:L/AT:N/PR:L/UI:P/VC:N/VI:N/VA:N/SC:L/SI:L/SA:N")
                .unwrap(),
        );
        draft.assets.push(Asset {
            host: "app.example".into(),
            port: Some(443),
            scheme: Some("https".into()),
            url: Some("https://app.example/profile".into()),
            parameter: Some("bio".into()),
            service_ref: None,
        });
        draft.description = "# Summary\n\n`<script>` runs.\n".into();
        draft.references = vec![Reference::Cwe(79), Reference::Owasp("A03:2021".into())];
        draft.tags = ["xss".to_owned(), "stored".to_owned()].into();
        draft.author = "tester".into();
        draft.origin = Some(Origin {
            kind: OriginKind::History,
            reference: "#12".into(),
        });
        let draft = draft.normalise().unwrap();
        let mut blobs = BTreeMap::new();
        let mut evidence = Vec::new();
        for new in [
            NewEvidence {
                kind: NewEvidenceKind::Exchange {
                    request: Bytes::from_static(
                        b"POST /profile HTTP/1.1\r\nHost: app.example\r\n\r\nbio=<script>",
                    ),
                    response: Some(Bytes::from_static(b"HTTP/1.1 200 OK\r\n\r\n<script>")),
                    target: Target::new(Scheme::Https, "app.example", 443),
                    source_history: Some(HistoryId(12)),
                    request_truncated: false,
                    response_truncated: true,
                    highlights: vec![Highlight {
                        side: Side::Response,
                        range: 19..27,
                        note: Some("reflected".into()),
                    }],
                },
                caption: Some("the request".into()),
            },
            NewEvidence::note("Also in /admin preview."),
            NewEvidence::attachment("shot.png", &b"\x89PNG\r\n\x1a\nxx"[..]),
        ] {
            let (ev, bs) = new
                .prepare(EvidenceId::generate_at(at).unwrap(), id, at)
                .unwrap();
            for (r, b) in bs {
                blobs.insert(r.sha256, b);
            }
            evidence.push(ev);
        }
        Bundle {
            exported_at: at,
            findings: vec![BundledFinding {
                finding: Finding {
                    id,
                    seq: 1,
                    draft,
                    evidence: evidence.iter().map(|e| e.id).collect(),
                    created_at: at,
                    updated_at: at,
                    version: 3,
                },
                evidence,
            }],
            blobs,
        }
    }

    #[test]
    fn round_trips_to_an_equal_model() {
        let bundle = sample();
        let json = to_json(&bundle).unwrap();
        let text = String::from_utf8(json.clone()).unwrap();
        assert!(text.contains(r#""schema": "hexe.findings/v1""#), "{text}");
        assert_eq!(from_json(&json).unwrap(), bundle);
        // Without evidence bytes it still reads.
        let mut bare = bundle.clone();
        bare.blobs.clear();
        assert_eq!(from_json(&to_json(&bare).unwrap()).unwrap(), bare);
    }

    /// Only the current schema tag is accepted; any other is refused.
    #[test]
    fn refuses_a_foreign_schema_tag() {
        assert_eq!(
            tamper(|v| v["schema"] = "other.findings/v1".into()).unwrap_err(),
            JsonError::Schema
        );
        assert_eq!(
            tamper(|v| v["schema"] = "hexe.findings/v9".into()).unwrap_err(),
            JsonError::Schema
        );
    }

    fn tamper(f: impl FnOnce(&mut serde_json::Value)) -> Result<Bundle, JsonError> {
        let mut v: serde_json::Value =
            serde_json::from_slice(&to_json(&sample()).unwrap()).unwrap();
        f(&mut v);
        from_json(&serde_json::to_vec(&v).unwrap())
    }

    /// QA (L4): a document over [`LOCATE_MAX_BYTES`] with a data error is
    /// not read again as a JSON tree (up to ~16× its size in memory); it
    /// still gets serde's reason, without the place. Both entry points.
    #[test]
    fn big_documents_are_not_located_as_a_tree() {
        let mut v: serde_json::Value =
            serde_json::from_slice(&to_json(&sample()).unwrap()).unwrap();
        v["findings"][0]["finding"]["severity"] = "ultra".into();
        // Padding after the findings: an ignored field.
        v["zz_pad"] = "x".repeat(LOCATE_MAX_BYTES + 1).into();
        let bytes = serde_json::to_vec(&v).unwrap();
        assert!(bytes.len() > LOCATE_MAX_BYTES);
        for e in [
            from_json(&bytes).unwrap_err(),
            from_reader(|| Ok(std::io::Cursor::new(bytes.clone())), 1 << 30).unwrap_err(),
        ] {
            let JsonError::Data { index, reason, .. } = &e else {
                panic!("{e:?}");
            };
            assert_eq!(*index, None, "{e}");
            assert!(reason.contains("ultra"), "{e}");
            // Q1: serde's reason, not a claim it is no findings document.
            assert!(e.to_string().starts_with("unknown variant"), "{e}");
        }
    }

    /// QA-164: a data error names the finding, the field and why (not the
    /// position at the end of the object); a UTF-8 BOM is skipped.
    #[test]
    fn data_errors_name_the_field_and_a_bom_is_fine() {
        let e = tamper(|v| v["findings"][0]["finding"]["severity"] = "ultra".into()).unwrap_err();
        let text = e.to_string();
        assert!(
            text.starts_with("finding 0: finding.severity: unknown variant \"ultra\""),
            "{text}"
        );
        assert!(!text.contains(" at line "), "{text}");
        let e = tamper(|v| {
            if let Some(f) = v["findings"][0]["finding"].as_object_mut() {
                f.remove("title");
            }
        })
        .unwrap_err();
        assert!(
            e.to_string().starts_with("finding 0: title: missing field"),
            "{e}"
        );
        // A control character the document holds comes out escaped.
        let e = tamper(|v| v["findings"][0]["finding"]["severity"] = "x\u{1b}[2J".into())
            .unwrap_err()
            .to_string();
        assert!(!e.contains('\u{1b}'), "{e}");
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend(to_json(&sample()).unwrap());
        assert!(from_json(&bom).is_ok());
        let read = from_reader(|| Ok(std::io::Cursor::new(bom.clone())), 1 << 30);
        assert!(read.is_ok(), "{read:?}");
        // Streaming finds the field too.
        let mut v: serde_json::Value =
            serde_json::from_slice(&to_json(&sample()).unwrap()).unwrap();
        v["findings"][0]["finding"]["severity"] = "ultra".into();
        let bytes = serde_json::to_vec(&v).unwrap();
        let e = from_reader(|| Ok(std::io::Cursor::new(bytes.clone())), 1 << 30).unwrap_err();
        assert!(e.to_string().contains("finding.severity"), "{e}");
    }

    /// QA-202: type errors name the field too, and the valid values are
    /// listed whole.
    #[test]
    fn type_errors_name_the_field_and_list_every_value() {
        type Tamper = fn(&mut serde_json::Value);
        let cases: [(&str, Tamper); 6] = [
            (
                "finding 0: finding.title: invalid type: null, expected a string",
                |v| {
                    v["findings"][0]["finding"]["title"] = serde_json::Value::Null;
                },
            ),
            (
                "finding 0: finding.seq: invalid type: string \"one\", expected u32",
                |v| {
                    v["findings"][0]["finding"]["seq"] = "one".into();
                },
            ),
            (
                "finding 0: finding.version: invalid value: integer \"-1\", expected u64",
                |v| {
                    v["findings"][0]["finding"]["version"] = (-1).into();
                },
            ),
            (
                "finding 0: finding.references[0].id: invalid type: string \"x\", expected u32",
                |v| {
                    v["findings"][0]["finding"]["references"] =
                        serde_json::json!([{"kind": "cwe", "id": "x"}]);
                },
            ),
            (
                "finding 0: evidence: invalid type: map, expected a sequence",
                |v| {
                    v["findings"][0]["evidence"] = serde_json::json!({});
                },
            ),
            (
                "finding 0: finding.assets[0].port: invalid value: integer \"70000\", expected u16",
                |v| {
                    v["findings"][0]["finding"]["assets"] =
                        serde_json::json!([{"host": "a", "port": 70000}]);
                },
            ),
        ];
        for (want, f) in cases {
            let e = tamper(f).unwrap_err().to_string();
            assert_eq!(e, want);
        }
        let e = tamper(|v| v["findings"][0]["finding"]["severity"] = "ultra".into())
            .unwrap_err()
            .to_string();
        assert!(
            e.ends_with(
                "expected one of \"none\", \"info\", \"low\", \"medium\", \"high\", \"critical\""
            ),
            "{e}"
        );
        // A long value the document holds is still capped.
        let e = tamper(|v| v["findings"][0]["finding"]["severity"] = "u".repeat(5000).into())
            .unwrap_err()
            .to_string();
        assert!(e.len() < 600, "{e}");
        assert!(e.contains("\"critical\""), "{e}");
    }

    #[test]
    fn refuses_hostile_documents() {
        assert!(matches!(from_json(b"{"), Err(JsonError::Syntax { .. })));
        assert!(matches!(from_json(b"[]"), Err(JsonError::Syntax { .. })));
        assert_eq!(
            tamper(|v| v["schema"] = "hexe.findings/v9".into()).unwrap_err(),
            JsonError::Schema
        );
        assert!(matches!(
            tamper(|v| v["findings"][0]["finding"]["title"] = "x".repeat(2000).into()),
            Err(JsonError::Invalid { index: 0, .. })
        ));
        // A typed score is ignored; a bad vector is refused.
        assert!(matches!(
            tamper(|v| v["findings"][0]["finding"]["cvss"]["vector"] = "CVSS:4.0/AV:N".into()),
            Err(JsonError::Data { .. })
        ));
        // Severity that contradicts the vector.
        assert!(matches!(
            tamper(|v| v["findings"][0]["finding"]["severity"] = "critical".into()),
            Err(JsonError::Invalid { .. })
        ));
        assert!(matches!(
            tamper(
                |v| v["findings"][0]["evidence"][0]["highlights"][0]["range"]["end"] = 9999.into()
            ),
            Err(JsonError::Invalid { .. })
        ));
        assert!(matches!(
            tamper(|v| {
                let f = v["findings"][0].clone();
                v["findings"].as_array_mut().unwrap().push(f);
            }),
            Err(JsonError::Inconsistent { index: 1, .. })
        ));
        assert!(matches!(
            tamper(|v| v["findings"][0]["evidence"]
                .as_array_mut()
                .unwrap()
                .truncate(1)),
            Err(JsonError::Inconsistent { .. })
        ));
        assert!(matches!(
            tamper(|v| {
                let blobs = v["blobs"].as_object_mut().unwrap();
                let key = blobs.keys().next().unwrap().clone();
                blobs.insert(key, "AAAA".into());
            }),
            Err(JsonError::Blob {
                reason: "does not match its hash",
                ..
            })
        ));
        assert!(matches!(
            tamper(|v| v["blobs"]["nothex"] = "AAAA".into()),
            Err(JsonError::Blob { .. })
        ));
    }

    /// QA-163: a blob error names 12 hex digits, then the reason.
    #[test]
    fn blob_errors_lead_with_a_short_key_then_the_reason() {
        assert_eq!(MAX_BLOB_BYTES, 32 << 20, "OVER_CAP says 32 MiB");
        let e = tamper(|v| {
            let blobs = v["blobs"].as_object_mut().unwrap();
            let key = blobs.keys().next().unwrap().clone();
            blobs.insert(key, "AAAA".into());
        })
        .err()
        .unwrap()
        .to_string();
        let (key, reason) = e
            .strip_prefix("blob ")
            .and_then(|r| r.split_once("… "))
            .unwrap();
        assert_eq!(key.len(), 12, "{e}");
        assert!(key.bytes().all(|b| b.is_ascii_hexdigit()), "{e}");
        assert_eq!(reason, "does not match its hash");
        let orphan = BlobRef::of(b"x").hex();
        let e = tamper(|v| v["blobs"][orphan.as_str()] = "eA==".into())
            .err()
            .unwrap()
            .to_string();
        assert_eq!(
            e,
            format!("blob {}… is not used by any evidence", &orphan[..12])
        );
        let short = tamper(|v| v["blobs"]["nothex"] = "AAAA".into())
            .err()
            .unwrap()
            .to_string();
        assert_eq!(short, "blob nothex is not a SHA-256 key");
        assert_eq!(short_key("ab…"), "ab…");
    }

    /// Regressions (V1 QA): hostile imports beyond field validation.
    #[test]
    fn refuses_orphans_lengths_nesting_and_huge_base64() {
        // A well-formed blob that no evidence names.
        let orphan = BlobRef::of(b"x").hex();
        assert!(matches!(
            tamper(|v| v["blobs"][orphan.as_str()] = "eA==".into()),
            Err(JsonError::Blob {
                reason: "is not used by any evidence",
                ..
            })
        ));
        // Evidence claiming another length than its blob (highlights are
        // checked against the claimed length, so it must be the real one).
        assert!(matches!(
            tamper(|v| v["findings"][0]["evidence"][0]["request"]["len"] = 100_000.into()),
            Err(JsonError::Inconsistent { .. })
        ));
        // Base64 over the cap is refused from its length, before decoding.
        let huge = "A".repeat((MAX_BLOB_BYTES / 3 + 2) * 4);
        let key = BlobRef::of(b"y").hex();
        assert!(matches!(
            tamper(|v| v["blobs"][key.as_str()] = huge.clone().into()),
            Err(JsonError::Blob {
                reason: OVER_CAP,
                ..
            })
        ));
        // Deep nesting: skipped iteratively where a field is ignored; where
        // `#[serde(flatten)]` buffers unknown fields (finding, evidence)
        // serde_json's depth limit refuses it. No stack overflow either way.
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        let text = String::from_utf8(to_json(&sample()).unwrap()).unwrap();
        let top = text.replacen('{', &format!("{{\"x\":{deep},"), 1);
        assert_eq!(
            from_json(top.as_bytes()).unwrap(),
            from_json(text.as_bytes()).unwrap()
        );
        for (anchor, with) in [
            ("\"finding\": {", format!("\"finding\": {{\"x\":{deep},")),
            (
                "\"type\": \"exchange\"",
                format!("\"type\": \"exchange\", \"x\":{deep}"),
            ),
        ] {
            assert!(text.contains(anchor), "{anchor}");
            let nested = text.replacen(anchor, &with, 1);
            assert!(
                matches!(from_json(nested.as_bytes()), Err(JsonError::Syntax { .. })),
                "{anchor}"
            );
        }
        // Evidence ids colliding across findings.
        assert!(matches!(
            tamper(|v| {
                let mut f = v["findings"][0].clone();
                f["finding"]["id"] = "01900000-0000-7000-8000-000000000001".into();
                f["finding"]["seq"] = 2.into();
                for e in f["evidence"].as_array_mut().unwrap() {
                    e["finding"] = "01900000-0000-7000-8000-000000000001".into();
                }
                v["findings"].as_array_mut().unwrap().push(f);
            }),
            Err(JsonError::Inconsistent {
                index: 1,
                reason: "duplicate evidence id"
            })
        ));
    }

    proptest::proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..512)) {
            let _ = from_json(&bytes);
        }

        #[test]
        fn mutated_documents_never_panic(cut in 0usize..4000, byte in proptest::num::u8::ANY) {
            let mut json = to_json(&sample()).unwrap();
            let at = cut % json.len().max(1);
            if let Some(b) = json.get_mut(at) {
                *b = byte;
            }
            let _ = from_json(&json);
            json.truncate(at);
            let _ = from_json(&json);
        }

        #[test]
        fn hostile_values_never_panic(s in "\\PC{0,64}", n in proptest::num::i64::ANY) {
            for doc in [
                format!(r#"{{"schema":"{SCHEMA}","exported_at":"2026-01-01T00:00:00Z","findings":[{{"finding":{{"id":{s:?},"seq":{n}}},"evidence":[]}}]}}"#),
                format!(r#"{{"schema":"{SCHEMA}","exported_at":{s:?},"findings":[],"blobs":{{{s:?}:{s:?}}}}}"#),
            ] {
                let _ = from_json(doc.as_bytes());
            }
        }
    }

    /// The last RFC 3339 second, west of UTC: the year 10000 in UTC, which
    /// `time` cannot hold.
    const PAST_9999: &str = "9999-12-31T23:59:59-01:00";

    /// CRASHFILES-2: a received document with such a time is refused or
    /// imported; the import used to panic while writing the evidence row.
    #[tokio::test]
    async fn an_import_with_a_time_past_9999_does_not_panic() {
        use crate::findings::{FindingsError, FindingsStore, StoreOptions};
        let read = tamper(|v| {
            v["findings"][0]["evidence"][0]["created_at"] = PAST_9999.into();
        });
        let Ok(bundle) = read else {
            return; // refused while reading: fine
        };
        let store = FindingsStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap();
        let got = store.import(bundle).await;
        assert!(!matches!(got, Err(FindingsError::Worker(_))), "{got:?}");
    }

    /// CRASHFILES-2: a finding with such a time can be exported (or was
    /// refused when it was read).
    #[test]
    fn exporting_a_time_past_9999_does_not_panic() {
        for key in ["created_at", "updated_at"] {
            let read = tamper(|v| v["findings"][0]["finding"][key] = PAST_9999.into());
            if let Ok(bundle) = read {
                let _ = to_json(&bundle);
                let _ = crate::findings::export::markdown(&bundle, None);
            }
        }
    }

    proptest::proptest! {
        /// Any time a database column can hold is written or refused.
        #[test]
        fn any_stored_time_is_written_without_a_panic(us in proptest::prelude::any::<i64>()) {
            let d = Duration::from_micros(us.unsigned_abs());
            let at = if us < 0 { UNIX_EPOCH - d } else { UNIX_EPOCH + d };
            let mut bundle = sample();
            bundle.findings[0].finding.created_at = at;
            if let Ok(json) = to_json(&bundle) {
                proptest::prop_assert!(from_json(&json).is_ok());
            }
        }
    }
}
