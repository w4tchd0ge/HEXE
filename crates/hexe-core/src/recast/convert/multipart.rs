//! `multipart/form-data` reading (over the span-exact parser of
//! [`crate::http::multipart`]) and writing (RFC 7578: CRLF line breaks, one
//! `Content-Disposition: form-data` per part, a boundary that never occurs
//! in the content).

use ring::rand::{SecureRandom, SystemRandom};

use super::{shown, ConvertError, Field, FileMeta};
use crate::http::parse::{parse_header_params, split_header_value};
use crate::http::HttpMessage;

/// The longest boundary RFC 2046 allows.
pub const MAX_BOUNDARY_LEN: usize = 70;

/// The fixed start of a drawn boundary (the browser habit of leading dashes
/// keeps it readable in a raw view).
const BOUNDARY_PREFIX: &[u8] = b"----HexeFormBoundary";

/// Random characters after [`BOUNDARY_PREFIX`] (~143 bits).
const BOUNDARY_RANDOM: usize = 24;

/// How many random boundaries are drawn before giving up on a collision.
const BOUNDARY_TRIES: usize = 8;

const ALNUM: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// True for a boundary [`build_multipart`] writes unquoted: 1 to
/// [`MAX_BOUNDARY_LEN`] bytes of ASCII letters, digits and `'+-_.`
/// (RFC 2046 `bchars` that are also header token characters).
pub fn valid_boundary(boundary: &[u8]) -> bool {
    (1..=MAX_BOUNDARY_LEN).contains(&boundary.len())
        && boundary
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'\'' | b'+' | b'-' | b'_' | b'.'))
}

/// A random boundary: `----HexeFormBoundary` and 24 random letters and
/// digits.
pub fn new_boundary() -> Result<Vec<u8>, ConvertError> {
    let mut random = [0u8; BOUNDARY_RANDOM];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| ConvertError::Random)?;
    let mut out = BOUNDARY_PREFIX.to_vec();
    out.extend(random.iter().map(|r| {
        ALNUM
            .get(usize::from(*r) % ALNUM.len())
            .copied()
            .unwrap_or(b'0')
    }));
    Ok(out)
}

/// True if `needle` occurs in `hay`.
fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && needle.len() <= hay.len()
        && hay.windows(needle.len()).any(|w| w == needle)
}

/// True if `boundary` occurs anywhere in the content of `fields`.
pub(super) fn collides(fields: &[Field], boundary: &[u8]) -> bool {
    fields.iter().any(|f| {
        contains(&f.name, boundary)
            || contains(&f.value, boundary)
            || f.file.as_ref().is_some_and(|m| {
                contains(&m.filename, boundary)
                    || m.content_type
                        .as_deref()
                        .is_some_and(|c| contains(c, boundary))
            })
    })
}

/// True if `name` can stand inside a quoted header parameter unescaped and
/// unambiguously: no `"`, `\`, CR, LF or NUL.
fn part_name_ok(name: &[u8]) -> bool {
    !name
        .iter()
        .any(|b| matches!(b, b'"' | b'\\' | b'\r' | b'\n' | 0))
}

/// Refuses a field whose name, filename or content type cannot be written
/// into a part header.
pub(super) fn check_part(f: &Field) -> Result<(), ConvertError> {
    if !part_name_ok(&f.name) {
        return Err(ConvertError::NotAPartName(shown(&f.name)));
    }
    if let Some(meta) = &f.file {
        if !part_name_ok(&meta.filename) {
            return Err(ConvertError::NotAPartName(shown(&meta.filename)));
        }
        if meta
            .content_type
            .as_deref()
            .is_some_and(|c| c.is_empty() || c.iter().any(|b| b.is_ascii_control()))
        {
            return Err(ConvertError::BadPartContentType(shown(&f.name)));
        }
    }
    Ok(())
}

/// Appends one part (delimiter line, headers, blank line, value, CRLF).
pub(super) fn write_part(f: &Field, boundary: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(b"--");
    out.extend_from_slice(boundary);
    out.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
    out.extend_from_slice(&f.name);
    out.push(b'"');
    if let Some(meta) = &f.file {
        out.extend_from_slice(b"; filename=\"");
        out.extend_from_slice(&meta.filename);
        out.extend_from_slice(b"\"\r\nContent-Type: ");
        out.extend_from_slice(
            meta.content_type
                .as_deref()
                .unwrap_or(b"application/octet-stream"),
        );
    }
    out.extend_from_slice(b"\r\n\r\n");
    out.extend_from_slice(&f.value);
    out.extend_from_slice(b"\r\n");
}

/// `fields` as a `multipart/form-data` body and the boundary used. With
/// `boundary` given it must be [`valid_boundary`] and must not occur in the
/// content; otherwise a random one is drawn until it does not. Each part is
/// `Content-Disposition: form-data; name="…"` (plus `; filename="…"` and a
/// `Content-Type`, `application/octet-stream` by default, for a file), a
/// blank line and the value bytes as they are (binary included).
pub fn build_multipart(
    fields: &[Field],
    boundary: Option<&[u8]>,
) -> Result<(Vec<u8>, Vec<u8>), ConvertError> {
    for f in fields {
        check_part(f)?;
    }
    let boundary = match boundary {
        Some(b) if !valid_boundary(b) => return Err(ConvertError::BadBoundary),
        Some(b) if collides(fields, b) => return Err(ConvertError::BoundaryCollides),
        Some(b) => b.to_vec(),
        None => {
            let mut drawn = None;
            for _ in 0..BOUNDARY_TRIES {
                let b = new_boundary()?;
                if !collides(fields, &b) {
                    drawn = Some(b);
                    break;
                }
            }
            drawn.ok_or(ConvertError::BoundaryCollides)?
        }
    };
    let size: usize = fields
        .iter()
        .map(|f| f.name.len() + f.value.len() + 128)
        .sum();
    let mut out = Vec::with_capacity(size + boundary.len() * (fields.len() + 1));
    for f in fields {
        write_part(f, &boundary, &mut out);
    }
    out.extend_from_slice(b"--");
    out.extend_from_slice(&boundary);
    out.extend_from_slice(b"--\r\n");
    Ok((out, boundary))
}

fn malformed(reason: &'static str) -> ConvertError {
    ConvertError::Malformed {
        format: "multipart",
        reason,
    }
}

/// The fields of `msg`'s multipart body. Refuses a body the parser could
/// not split, one without a close delimiter or with more parts than are
/// modelled, a part without a header block or a `name`, and a part whose
/// headers carry more than `Content-Disposition: form-data; name;
/// filename` and (for a file) `Content-Type` (`filename*`, other
/// parameters, other headers), because the other formats would drop them.
/// The preamble and epilogue, which servers ignore, are not read.
pub(super) fn read(msg: &HttpMessage) -> Result<Vec<Field>, ConvertError> {
    let buf = msg.as_bytes();
    let mp = msg
        .parsed()
        .multipart
        .as_ref()
        .ok_or_else(|| malformed("no boundary or no delimiter"))?;
    if mp.truncated {
        return Err(ConvertError::Truncated);
    }
    if !mp.closed {
        return Err(malformed("no close delimiter"));
    }
    let mut fields = Vec::with_capacity(mp.parts.len());
    for part in &mp.parts {
        if part.blank_line.is_none() {
            return Err(malformed("a part has no blank line after its headers"));
        }
        let mut name = None;
        let mut filename = None;
        let mut content_type = None;
        let mut dispositions = 0;
        for h in &part.headers {
            let label = name.map_or_else(String::new, |n: &[u8]| shown(n));
            if h.separator.is_none() {
                return Err(ConvertError::PartHeaders(label));
            }
            let header = msg.span_bytes(h.name);
            if header.eq_ignore_ascii_case(b"content-type") && content_type.is_none() {
                content_type = Some(msg.span_bytes(h.value).to_vec());
                continue;
            }
            if !header.eq_ignore_ascii_case(b"content-disposition") || dispositions > 0 {
                return Err(ConvertError::PartHeaders(label));
            }
            dispositions += 1;
            let (kind, params) = split_header_value(buf, h.value);
            if !msg.span_bytes(kind).eq_ignore_ascii_case(b"form-data") {
                return Err(ConvertError::PartHeaders(label));
            }
            for p in parse_header_params(buf, params) {
                let key = msg.span_bytes(p.name);
                let unclosed = p.raw_value.is_some_and(|raw| {
                    let raw = msg.span_bytes(raw);
                    raw.starts_with(b"\"") && (raw.len() < 2 || !raw.ends_with(b"\""))
                });
                let value = p.value.map(|v| msg.span_bytes(v));
                let slot = if key.eq_ignore_ascii_case(b"name") {
                    &mut name
                } else if key.eq_ignore_ascii_case(b"filename") {
                    &mut filename
                } else {
                    return Err(ConvertError::PartHeaders(label));
                };
                match value {
                    Some(v) if slot.is_none() && !unclosed && part_name_ok(v) => *slot = Some(v),
                    _ => return Err(ConvertError::PartHeaders(label)),
                }
            }
        }
        let name = name.ok_or(ConvertError::UnnamedPart)?;
        let value = msg.span_bytes(part.body).to_vec();
        fields.push(match filename {
            Some(fname) => Field {
                name: name.to_vec(),
                value,
                file: Some(FileMeta {
                    filename: fname.to_vec(),
                    content_type,
                }),
            },
            None if content_type.is_some() => {
                return Err(ConvertError::PartHeaders(shown(name)));
            }
            None => Field::text(name, value),
        });
    }
    Ok(fields)
}

/// `msg` (a closed `multipart/form-data` body) with `part` inserted before
/// the close delimiter: every existing byte (preamble, parts, their
/// headers, the epilogue) stays as written. Refuses a part the boundary
/// occurs in (the boundary of an existing body is not changed).
pub(super) fn append(msg: &HttpMessage, part: &Field) -> Result<Vec<u8>, ConvertError> {
    check_part(part)?;
    let mp = msg
        .parsed()
        .multipart
        .as_ref()
        .ok_or_else(|| malformed("no boundary or no delimiter"))?;
    if mp.truncated {
        return Err(ConvertError::Truncated);
    }
    let close = match (mp.closed, mp.delimiters.last()) {
        (true, Some(close)) => *close,
        _ => return Err(malformed("no close delimiter")),
    };
    let boundary = msg.span_bytes(mp.boundary).to_vec();
    if collides(std::slice::from_ref(part), &boundary) {
        return Err(ConvertError::BoundaryCollides);
    }
    let body = msg.body_span();
    let at = close
        .start
        .checked_sub(body.start)
        .ok_or_else(|| malformed("delimiter outside the body"))?;
    let old = msg.body();
    let (head, tail) = (
        old.get(..at).unwrap_or_default(),
        old.get(at..).unwrap_or_default(),
    );
    let mut out = Vec::with_capacity(old.len() + part.value.len() + boundary.len() + 128);
    out.extend_from_slice(head);
    write_part(part, &boundary, &mut out);
    out.extend_from_slice(tail);
    Ok(out)
}
