//! Context encodings applied to raw payloads before they are inserted.
//!
//! Every encoding is a pure bytes → bytes function that never fails and
//! never panics. Bytes that need no escaping pass through unchanged, so a
//! payload of plain alphanumerics is inserted verbatim everywhere.

use serde::{Deserialize, Serialize};

/// Default "URL-encode these characters" set for Ritual payloads.
pub const DEFAULT_URL_ENCODE_CHARS: &str = "./\\=<>?+&*;:\"{}|^`#";

/// How a payload is encoded for the context it lands in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "chars", rename_all = "snake_case")]
pub enum Encoding {
    /// Inserted verbatim (headers, multipart bodies, numbers, raw tests).
    #[default]
    None,
    /// Query or url-encoded body value: everything except RFC 3986
    /// unreserved bytes (`A-Za-z0-9-._~`) is percent-encoded (space as
    /// `%20`, which form decoders also accept).
    UrlForm,
    /// One path segment: like [`UrlForm`](Self::UrlForm) but RFC 3986
    /// sub-delimiters, `:` and `@` stay literal; `/`, `?`, `#` and `%` are
    /// always encoded.
    UrlPath,
    /// The inside of a JSON string: `"` and `\` escaped, control bytes as
    /// `\n`, `\t`, … or `\u00XX`. Other bytes (UTF-8 or not) pass through.
    JsonString,
    /// A cookie value: `;`, `,`, space, `"`, `\`, `%`, control and non-ASCII
    /// bytes percent-encoded.
    Cookie,
    /// Percent-encode exactly these ASCII characters (the per-attack
    /// "payload encoding"); everything else is inserted verbatim.
    UrlChars(String),
    /// [`UrlChars`](Self::UrlChars) plus every byte that cannot stand raw
    /// in a request line: space, control and non-ASCII bytes (QA-1532, a
    /// Quick Cast at a request-line spot the classifier could not name).
    UrlCharsLine(String),
}

impl Encoding {
    /// [`Encoding::UrlChars`] for `chars`.
    pub fn url_chars(chars: &str) -> Self {
        Self::UrlChars(chars.to_owned())
    }

    /// Short label for tables and menus.
    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::UrlForm => "URL (form)",
            Self::UrlPath => "URL (path)",
            Self::JsonString => "JSON string",
            Self::Cookie => "cookie",
            Self::UrlChars(_) => "URL-encode chars",
            Self::UrlCharsLine(_) => "URL-encode chars + line-unsafe",
        }
    }

    /// Encodes `payload` for this context.
    pub fn apply(&self, payload: &[u8]) -> Vec<u8> {
        match self {
            Self::None => payload.to_vec(),
            Self::UrlForm => percent(payload, |b| !is_unreserved(b)),
            Self::UrlPath => percent(payload, |b| {
                !(is_unreserved(b) || b"!$&'()*+,;=:@".contains(&b))
            }),
            Self::Cookie => percent(payload, |b| {
                b";, \"\\%".contains(&b) || b.is_ascii_control() || !b.is_ascii()
            }),
            Self::UrlChars(chars) => {
                let set = chars.as_bytes();
                percent(payload, |b| b.is_ascii() && set.contains(&b))
            }
            Self::UrlCharsLine(chars) => {
                let set = chars.as_bytes();
                percent(payload, |b| {
                    b == b' ' || b.is_ascii_control() || !b.is_ascii() || set.contains(&b)
                })
            }
            Self::JsonString => json_escape(payload),
        }
    }
}

const fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// Percent-encodes the bytes `escape` selects. `HEX` is indexed by a
/// nibble (`< 16`), so the lookups cannot go out of bounds.
fn percent(input: &[u8], escape: impl Fn(u8) -> bool) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(input.len());
    for &b in input {
        if escape(b) {
            out.push(b'%');
            out.push(HEX[usize::from(b >> 4)]);
            out.push(HEX[usize::from(b & 0x0F)]);
        } else {
            out.push(b);
        }
    }
    out
}

/// JSON string escaping; `HEX` is indexed by a nibble (`< 16`).
fn json_escape(input: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(input.len() + 2);
    for &b in input {
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0C => out.extend_from_slice(b"\\f"),
            0x00..=0x1F => {
                out.extend_from_slice(b"\\u00");
                out.push(HEX[usize::from(b >> 4)]);
                out.push(HEX[usize::from(b & 0x0F)]);
            }
            _ => out.push(b),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_form_encodes_everything_but_unreserved() {
        assert_eq!(
            Encoding::UrlForm.apply(b"a b&c=d+e%/~._-"),
            b"a%20b%26c%3Dd%2Be%25%2F~._-"
        );
        assert_eq!(Encoding::UrlForm.apply(b"\xff\x00"), b"%FF%00");
    }

    #[test]
    fn url_path_keeps_sub_delims() {
        assert_eq!(
            Encoding::UrlPath.apply(b"a;b=c/d?e#f%g h:@"),
            b"a;b=c%2Fd%3Fe%23f%25g%20h:@"
        );
    }

    #[test]
    fn json_string_escapes() {
        assert_eq!(
            Encoding::JsonString.apply(b"a\"b\\c\nd\x01\xc3\xa9"),
            b"a\\\"b\\\\c\\nd\\u0001\xc3\xa9"
        );
    }

    #[test]
    fn cookie_and_url_chars() {
        assert_eq!(Encoding::Cookie.apply(b"a;b c=d"), b"a%3Bb%20c=d");
        assert_eq!(
            Encoding::url_chars(DEFAULT_URL_ENCODE_CHARS).apply(b"' or 1=1;--"),
            b"' or 1%3D1%3B--"
        );
        assert_eq!(Encoding::None.apply(b"\r\n"), b"\r\n");
        assert_eq!(
            Encoding::UrlCharsLine("=".into()).apply(b"a b\r\n\x00\xff=%"),
            b"a%20b%0D%0A%00%FF%3D%"
        );
    }

    #[test]
    fn serde_round_trip() {
        for e in [Encoding::None, Encoding::UrlForm, Encoding::url_chars("&=")] {
            let s = serde_json::to_string(&e).unwrap_or_default();
            assert_eq!(serde_json::from_str::<Encoding>(&s).ok(), Some(e));
        }
    }
}
