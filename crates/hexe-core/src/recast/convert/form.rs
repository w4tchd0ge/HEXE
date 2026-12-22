//! `application/x-www-form-urlencoded` reading and writing (the WHATWG URL
//! standard's urlencoded parser and serializer, over bytes).

use super::{shown, ConvertError, ConvertNote, Field, Notes};

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// `bytes` form-encoded: ASCII letters, digits and `*-._` as they are, a
/// space as `+`, every other byte as `%XX` (upper-case hex).
pub fn form_encode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(b),
            b' ' => out.push(b'+'),
            _ => {
                out.push(b'%');
                out.push(HEX[usize::from(b >> 4)]);
                out.push(HEX[usize::from(b & 0x0f)]);
            }
        }
    }
    out
}

/// `bytes` form-decoded: `+` is a space, `%XX` a byte; a `%` not followed by
/// two hex digits stays as written (as browsers and servers read it).
pub fn form_decode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hi = bytes.get(i + 1).and_then(|h| hex_value(*h));
            let lo = bytes.get(i + 2).and_then(|h| hex_value(*h));
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(hi << 4 | lo);
                i += 3;
                continue;
            }
        }
        out.push(if b == b'+' { b' ' } else { b });
        i += 1;
    }
    out
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The fields of a form body (or a query): `&`-separated, split at the
/// first `=`, decoded.
pub(super) fn parse(bytes: &[u8], notes: &mut Notes) -> Vec<Field> {
    let mut fields = Vec::new();
    for segment in bytes.split(|b| *b == b'&') {
        if segment.is_empty() {
            notes.add(ConvertNote::EmptySegments);
            continue;
        }
        let (name, value) = match segment.iter().position(|b| *b == b'=') {
            Some(eq) => (
                segment.get(..eq).unwrap_or_default(),
                segment.get(eq + 1..).unwrap_or_default(),
            ),
            None => {
                notes.add(ConvertNote::BareKey);
                (segment, &[][..])
            }
        };
        fields.push(Field::text(form_decode(name), form_decode(value)));
    }
    fields
}

/// `fields` as a form body; a file has no place in a form.
pub(super) fn write(fields: &[Field]) -> Result<Vec<u8>, ConvertError> {
    let mut out = Vec::new();
    for (i, f) in fields.iter().enumerate() {
        if f.file.is_some() {
            return Err(ConvertError::FilePart(shown(&f.name)));
        }
        if i > 0 {
            out.push(b'&');
        }
        out.extend_from_slice(&form_encode(&f.name));
        out.push(b'=');
        out.extend_from_slice(&form_encode(&f.value));
    }
    Ok(out)
}
