//! Context encodings applied to raw payloads before they are inserted.
//!
//! Every encoding is a pure bytes → bytes function that never fails and
//! never panics. Bytes that need no escaping pass through unchanged, so a
//! payload of plain alphanumerics is inserted verbatim everywhere.

use serde::{Deserialize, Serialize};

/// Default set of characters Ritual percent-encodes in payloads.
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
    /// SC4 `header.append`: the payload is one whole `Name: value` header
    /// line. CR, LF and NUL are percent-encoded (the payload can never become
    /// two lines), a leading space or tab too (it would fold into the header
    /// above), then the line's CRLF is added. An empty payload adds nothing.
    HeaderLine,
    /// SC4 `param.append` / `body.form.append`: `lead` (`&`, `?` or nothing)
    /// and then either a new pair (a payload with `=`, split at the first
    /// `=`, each side form-encoded) or a second copy of the parameter `name`
    /// with the payload as its form-encoded value. With an empty `name` a
    /// payload without `=` is a bare (valueless) name. An empty payload adds
    /// nothing.
    AppendPair {
        /// The existing parameter name a payload without `=` repeats, byte
        /// for byte as on the wire (never a lossy text copy, so a non-UTF-8
        /// name repeats exactly; only line-unsafe bytes are encoded).
        name: Vec<u8>,
        /// What goes before the pair: `&` after existing pairs, `?` to start
        /// a query, empty when the query or body is empty.
        lead: String,
    },
    /// SC4 `body.json.append`: the payload is one raw member text
    /// (`"key":value`), spliced in verbatim, after a comma when the object
    /// already has members. An empty payload adds nothing.
    JsonMember {
        /// The object has members, so the new one needs a leading comma.
        comma: bool,
    },
    /// SC7.c `body.xml.text` / `body.xml.attr`: `&`, `<`, `>`, `"` and `'`
    /// as their predefined entities, so the parsed text or attribute value
    /// equals the payload. Other bytes pass through.
    Xml,
    /// SC7.c `body.multipart.filename` / `body.multipart.type`: a value
    /// inside a part header line. `"`, CR, LF and NUL are percent-encoded
    /// (as browsers write a filename), so the payload can never close the
    /// quoted parameter or add a part header line.
    PartHeader,
    /// SC7.c a GraphQL string literal's inside: `"` and `\` escaped,
    /// control bytes as `\n`, `\t`, … or `\u00XX`; then, with `json`, the
    /// result JSON-escaped for a document carried in a JSON string.
    GraphqlString {
        /// The document sits inside a JSON string (`{"query": "…"}`).
        json: bool,
    },
    /// SC7.c nested encodings (plan §8 `nested-encoding`, JWT, GraphQL): the
    /// point's span covers a whole *carrier* value (a cookie holding
    /// `base64(json)`, a JWT's claims segment, a GraphQL document inside a
    /// JSON string). The payload is encoded for where it lands inside the
    /// decoded document, spliced in, and the document is re-encoded through
    /// every layer back to the carrier's bytes.
    Chain(Box<ChainEncoding>),
}

/// The chain-valued [`Encoding::Chain`] (SC7.c): a value inside a decoded
/// document and the Transmuter chain that rebuilds the carrier.
///
/// Placing a payload: encode it with `inner_encoding` (which may itself be
/// a chain, one nesting level down), splice it over `inner[start..end]`,
/// then run `layers` over the spliced document. Encoders never fail, so the
/// layers always produce the carrier's bytes; detectors only emit a chain
/// whose untouched value re-encodes byte for byte (the round trip).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChainEncoding {
    /// The decoded document the value sits in (every layer undone).
    pub inner: Vec<u8>,
    /// Start of the value's bytes in `inner` (as written there, still
    /// encoded for its own context).
    pub start: usize,
    /// End (exclusive) of the value's bytes in `inner`.
    pub end: usize,
    /// How a payload is encoded where it lands in `inner` (may itself be a
    /// [`Encoding::Chain`] for a further nesting level).
    pub inner_encoding: Encoding,
    /// The Transmuter chain that turns the spliced `inner` back into the
    /// carrier's bytes (applied first to last).
    pub layers: crate::transmuter::Chain,
}

impl ChainEncoding {
    /// The value at the innermost level, decoded for its own context (what
    /// a payload replaces; placing it again rebuilds the carrier byte for
    /// byte).
    pub fn inner_value(&self) -> Vec<u8> {
        match &self.inner_encoding {
            Encoding::Chain(c) => c.inner_value(),
            other => other.decode(self.written()),
        }
    }

    /// The value's bytes as written in `inner` (empty when the range is
    /// out of bounds, which a detector never emits).
    pub fn written(&self) -> &[u8] {
        self.inner.get(self.start..self.end).unwrap_or_default()
    }

    /// The carrier's bytes with `payload` placed (see the type docs). An
    /// out-of-bounds range places nothing and re-encodes `inner` as is.
    fn place(&self, payload: &[u8]) -> Vec<u8> {
        let encoded = self.inner_encoding.apply(payload);
        let (head, tail) = match (self.inner.get(..self.start), self.inner.get(self.end..)) {
            (Some(h), Some(t)) if self.start <= self.end => (h, t),
            _ => (self.inner.as_slice(), &[][..]),
        };
        let mut doc = Vec::with_capacity(head.len() + encoded.len() + tail.len());
        doc.extend_from_slice(head);
        doc.extend_from_slice(&encoded);
        doc.extend_from_slice(tail);
        let out = self.layers.apply(&doc);
        match (out.error, out.outputs.into_iter().last()) {
            // Encoders never fail; a decoding step in `layers` that does
            // leaves the document unencoded rather than half-encoded.
            (None, Some(last)) => last,
            _ => doc,
        }
    }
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
            Self::HeaderLine => "header line",
            Self::AppendPair { .. } => "name=value pair",
            Self::JsonMember { .. } => "JSON member",
            Self::Xml => "XML",
            Self::PartHeader => "part header",
            Self::GraphqlString { .. } => "GraphQL string",
            Self::Chain(_) => "nested",
        }
    }

    /// True if `payload` has the shape this encoding's point carries, so a
    /// check whose payloads serve several contexts sends each one only where
    /// it means what it says (SC4 review items 5 and 6). Only the shaped
    /// append points are choosy:
    /// - [`HeaderLine`](Self::HeaderLine): a `Name: value` line (a token
    ///   name before the first `:`); `_method=HEAD` is no header.
    /// - [`JsonMember`](Self::JsonMember): a `"key":value` member.
    /// - [`AppendPair`](Self::AppendPair): a `name=value` pair, or a plain
    ///   value to repeat the existing name with; a header line or a JSON
    ///   member is neither.
    ///
    /// Every other encoding takes any payload. An empty payload adds nothing
    /// anywhere, so it fits.
    pub fn fits(&self, payload: &[u8]) -> bool {
        if payload.is_empty() {
            return true;
        }
        match self {
            Self::HeaderLine => header_named(payload, false) && !names_framing_header(payload),
            Self::JsonMember { .. } => json_member_shaped(payload),
            Self::AppendPair { .. } => {
                payload.contains(&b'=')
                    || !(header_named(payload, true) || json_member_shaped(payload))
            }
            _ => true,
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
            Self::HeaderLine => header_line(payload),
            Self::AppendPair { name, lead } => append_pair(name, lead, payload),
            Self::JsonMember { comma } => {
                if payload.is_empty() {
                    return Vec::new();
                }
                let mut out = Vec::with_capacity(payload.len() + 1);
                if *comma {
                    out.push(b',');
                }
                out.extend_from_slice(payload);
                out
            }
            Self::Xml => xml_escape(payload),
            Self::PartHeader => percent(payload, |b| matches!(b, b'"' | b'\r' | b'\n' | 0)),
            Self::GraphqlString { json } => {
                let g = graphql_escape(payload);
                if *json {
                    json_escape(&g)
                } else {
                    g
                }
            }
            Self::Chain(chain) => chain.place(payload),
        }
    }

    /// The inverse of [`apply`](Self::apply) for a value point's raw bytes:
    /// the value decoded for its context. Percent escapes and JSON /
    /// GraphQL / XML escapes are undone (a malformed escape stays as
    /// written); a chain gives its innermost value. Structural encodings
    /// (an append point has no value of its own) return `raw` as is.
    pub fn decode(&self, raw: &[u8]) -> Vec<u8> {
        match self {
            Self::UrlForm => percent_decode(raw, true),
            Self::UrlPath
            | Self::Cookie
            | Self::UrlChars(_)
            | Self::UrlCharsLine(_)
            | Self::PartHeader => percent_decode(raw, false),
            Self::JsonString => json_unescape(raw),
            Self::Xml => xml_unescape(raw),
            Self::GraphqlString { json } => {
                if *json {
                    json_unescape(&json_unescape(raw))
                } else {
                    json_unescape(raw)
                }
            }
            Self::Chain(chain) => chain.inner_value(),
            Self::None | Self::HeaderLine | Self::AppendPair { .. } | Self::JsonMember { .. } => {
                raw.to_vec()
            }
        }
    }
}

impl Encoding {
    /// `raw` (a value as written in a message) changed to read `new`: only
    /// what differs is encoded for this context. The characters before and
    /// after the change keep the bytes they were written with, so editing
    /// the end of `a+b%2c1` does not turn the rest into `a%20b%2C`.
    /// Always [`decode`](Self::decode)s to `new`, or is
    /// [`apply`](Self::apply) of all of it.
    pub fn rewrite(&self, raw: &[u8], new: &[u8]) -> Vec<u8> {
        // Each written unit (an escape or a byte) and what it reads as.
        let mut units: Vec<(usize, usize)> = Vec::new();
        let (mut at, mut read) = (0usize, 0usize);
        let mut old = Vec::with_capacity(raw.len());
        while let Some(rest) = raw.get(at..).filter(|r| !r.is_empty()) {
            let unit = rest.get(..self.unit(rest)).unwrap_or(rest);
            let decoded = self.decode(unit);
            units.push((at, read));
            at += unit.len();
            read += decoded.len();
            old.extend_from_slice(&decoded);
        }
        units.push((at, read));
        if old != self.decode(raw) {
            return self.apply(new);
        }
        let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        // The last unit boundary at or before the first difference.
        let head = units.iter().rev().find(|(_, r)| *r <= same);
        let (head_raw, head_read) = head.copied().unwrap_or((0, 0));
        let most = old.len().min(new.len()).saturating_sub(head_read);
        let same = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(most)
            .take_while(|(a, b)| a == b)
            .count();
        let tail = units.iter().find(|(_, r)| old.len() - r <= same);
        let (tail_raw, tail_read) = tail.copied().unwrap_or((raw.len(), old.len()));
        let middle = new
            .get(head_read..new.len().saturating_sub(old.len() - tail_read))
            .unwrap_or_default();
        let mut out = raw.get(..head_raw).unwrap_or_default().to_vec();
        out.extend_from_slice(&self.apply(middle));
        out.extend_from_slice(raw.get(tail_raw..).unwrap_or_default());
        if self.decode(&out) == new {
            out
        } else {
            self.apply(new)
        }
    }

    /// Bytes of the escape (or the single byte) `rest` starts with.
    fn unit(&self, rest: &[u8]) -> usize {
        let hex = |r: std::ops::Range<usize>| {
            rest.get(r)
                .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit))
        };
        match (self, rest.first()) {
            (
                Self::UrlForm
                | Self::UrlPath
                | Self::Cookie
                | Self::UrlChars(_)
                | Self::UrlCharsLine(_)
                | Self::PartHeader,
                Some(b'%'),
            ) if hex(1..3) => 3,
            (Self::JsonString, Some(b'\\')) => match rest.get(1) {
                Some(b'u') if surrogate_pair(rest).is_some() => 12,
                Some(b'u') if hex(2..6) => 6,
                Some(_) => 2,
                None => 1,
            },
            (Self::Xml, Some(b'&')) => rest
                .iter()
                .take(14)
                .position(|b| *b == b';')
                .map_or(1, |i| i + 1),
            // One piece: these are decoded and encoded as a whole.
            (Self::GraphqlString { .. } | Self::Chain(_), _) => rest.len(),
            _ => 1,
        }
    }
}

/// [`Encoding::Xml`]: the five predefined entities.
fn xml_escape(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + 8);
    for &b in input {
        match b {
            b'&' => out.extend_from_slice(b"&amp;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            b'"' => out.extend_from_slice(b"&quot;"),
            b'\'' => out.extend_from_slice(b"&apos;"),
            _ => out.push(b),
        }
    }
    out
}

/// Undoes [`xml_escape`] plus decimal / hex character references; any
/// other `&…;` (a DTD entity) stays as written, never expanded.
fn xml_unescape(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        if b == b'&' {
            let end = raw
                .get(i + 1..)
                .and_then(|r| r.iter().take(12).position(|&c| c == b';'))
                .map(|p| i + 1 + p);
            if let Some(end) = end {
                let name = raw.get(i + 1..end).unwrap_or_default();
                let simple = match name {
                    b"amp" => Some(b'&'),
                    b"lt" => Some(b'<'),
                    b"gt" => Some(b'>'),
                    b"quot" => Some(b'"'),
                    b"apos" => Some(b'\''),
                    _ => None,
                };
                if let Some(v) = simple {
                    out.push(v);
                    i = end + 1;
                    continue;
                }
                let code = match name {
                    [b'#', b'x' | b'X', hex @ ..] => std::str::from_utf8(hex)
                        .ok()
                        .and_then(|h| u32::from_str_radix(h, 16).ok()),
                    [b'#', dec @ ..] => std::str::from_utf8(dec).ok().and_then(|d| d.parse().ok()),
                    _ => None,
                };
                if let Some(c) = code.and_then(char::from_u32) {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// [`Encoding::GraphqlString`]'s first step: a GraphQL string literal's
/// inside (the same escapes as JSON).
fn graphql_escape(input: &[u8]) -> Vec<u8> {
    json_escape(input)
}

/// `%XX` → byte (a malformed escape stays as written); `+` → space when
/// `plus`.
fn percent_decode(raw: &[u8], plus: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        if b == b'%' {
            let hex = raw
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = hex {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if plus && b == b'+' { b' ' } else { b });
        i += 1;
    }
    out
}

/// The character `rest` starts with when it is written as an escaped
/// surrogate pair (`\ud83d\ude00`, 12 bytes), as JSON writes one beyond
/// U+FFFF.
fn surrogate_pair(rest: &[u8]) -> Option<char> {
    let half = |at: usize| {
        let h = rest.get(at..at + 6)?.strip_prefix(b"\\u")?;
        if !h.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        u16::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()
    };
    let mut pair = char::decode_utf16([half(0)?, half(6)?]);
    // A lone half, or two characters of their own: no pair.
    let c = pair.next()?.ok()?;
    pair.next().is_none().then_some(c)
}

/// The inside of a JSON string, unescaped (`\"`, `\\`, `\n`, `\uXXXX`, …;
/// a surrogate pair is its one character); a malformed escape stays as
/// written.
pub(crate) fn json_unescape(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        if b != b'\\' {
            out.push(b);
            i += 1;
            continue;
        }
        let Some(&e) = raw.get(i + 1) else {
            out.push(b);
            break;
        };
        let simple = match e {
            b'"' => Some(b'"'),
            b'\\' => Some(b'\\'),
            b'/' => Some(b'/'),
            b'n' => Some(b'\n'),
            b't' => Some(b'\t'),
            b'r' => Some(b'\r'),
            b'b' => Some(0x08),
            b'f' => Some(0x0c),
            _ => None,
        };
        if let Some(v) = simple {
            out.push(v);
            i += 2;
            continue;
        }
        if let Some(c) = raw.get(i..).and_then(surrogate_pair) {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            i += 12;
            continue;
        }
        if e == b'u' {
            let code = raw
                .get(i + 2..i + 6)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .and_then(char::from_u32);
            if let Some(c) = code {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                i += 6;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// True if `payload` starts with an RFC 9110 token and a `:` (a header
/// line's `Name:`). With `spaced`, the `:` must also end the payload or be
/// followed by a space or tab (`Name: value`), so a URL value such as
/// `http://x` is not read as a header line.
fn header_named(payload: &[u8], spaced: bool) -> bool {
    let Some(colon) = payload.iter().position(|&b| b == b':') else {
        return false;
    };
    let Some(name) = payload.get(..colon) else {
        return false;
    };
    let token = !name.is_empty() && name.iter().all(|&b| is_tchar(b));
    let after = payload.get(colon + 1).copied();
    token && (!spaced || matches!(after, None | Some(b' ' | b'\t')))
}

/// True if a [`Encoding::HeaderLine`] payload names a framing header
/// (`Content-Length`, `Transfer-Encoding`, any case, the name trimmed): an
/// appended one would make the request's body length ambiguous (a second
/// length or a chunked body under a length), so it is refused, never sent
/// (SC4 review item 7). Smuggling tests are written as whole requests.
pub(crate) fn names_framing_header(payload: &[u8]) -> bool {
    let Some(colon) = payload.iter().position(|&b| b == b':') else {
        return false;
    };
    let name = payload.get(..colon).unwrap_or_default().trim_ascii();
    name.eq_ignore_ascii_case(b"content-length") || name.eq_ignore_ascii_case(b"transfer-encoding")
}

/// True if `payload` reads as a JSON object member: a quoted key, then `:`.
fn json_member_shaped(payload: &[u8]) -> bool {
    payload.first() == Some(&b'"') && payload.windows(2).skip(1).any(|w| w == b"\":")
}

/// RFC 9110 `tchar`.
const fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// [`Encoding::HeaderLine`]: one line, never folded, CRLF-terminated.
fn header_line(payload: &[u8]) -> Vec<u8> {
    if payload.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(payload.len() + 2);
    for (i, &b) in payload.iter().enumerate() {
        let unsafe_byte = matches!(b, b'\r' | b'\n' | 0) || (i == 0 && matches!(b, b' ' | b'\t'));
        if unsafe_byte {
            out.extend_from_slice(&percent(&[b], |_| true));
        } else {
            out.push(b);
        }
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// [`Encoding::AppendPair`]: `lead` plus a new pair or a repeated name.
fn append_pair(name: &[u8], lead: &str, payload: &[u8]) -> Vec<u8> {
    if payload.is_empty() {
        return Vec::new();
    }
    let form = |b: &[u8]| percent(b, |c| !is_unreserved(c));
    let mut out = lead.as_bytes().to_vec();
    match payload.iter().position(|&b| b == b'=') {
        Some(eq) => {
            let (key, value) = payload.split_at(eq);
            out.extend_from_slice(&form(key));
            out.push(b'=');
            out.extend_from_slice(&form(value.get(1..).unwrap_or_default()));
        }
        None if name.is_empty() => out.extend_from_slice(&form(payload)),
        None => {
            // The name as on the wire (it is already encoded there); only
            // bytes that cannot stand in a request line are escaped.
            out.extend_from_slice(&percent(name, |b| {
                b == b' ' || b.is_ascii_control() || !b.is_ascii()
            }));
            out.push(b'=');
            out.extend_from_slice(&form(payload));
        }
    }
    out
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
    fn a_rewrite_encodes_only_what_changed() {
        let form = Encoding::UrlForm;
        for (raw, new, want) in [
            ("a+b%2c1", "a b,2", "a+b%2c2"),
            ("a+b%2c1", "a b,1", "a+b%2c1"),
            ("a+b%2c1", "x&a b,1", "x%26a+b%2c1"),
            ("%3Cscript%3E", "<b>", "%3Cb%3E"),
            ("1", "", ""),
            ("", "a b", "a%20b"),
            ("aa", "aaa", "aaa"),
            ("100%", "100%1", "100%1"),
            ("100%", "100%41", "100%2541"),
        ] {
            let out = form.rewrite(raw.as_bytes(), new.as_bytes());
            assert_eq!(String::from_utf8_lossy(&out), want, "{raw} -> {new}");
        }
        assert_eq!(
            Encoding::JsonString.rewrite(br#"a\u00e9\/b"#, "a\u{e9}/\"c".as_bytes()),
            br#"a\u00e9\/\"c"#
        );
        assert_eq!(Encoding::Xml.rewrite(b"a&#38;b", b"a&<"), b"a&#38;&lt;");
        // PLAYTESTFIX-7: a surrogate pair is one character.
        let json = Encoding::JsonString;
        let emoji = br"a\ud83d\ude00b";
        assert_eq!(json.decode(emoji), "a\u{1f600}b".as_bytes());
        assert_eq!(
            json.rewrite(emoji, "a\u{1f600}c".as_bytes()),
            br"a\ud83d\ude00c"
        );
        assert_eq!(json.rewrite(emoji, b"ab"), b"ab");
        // A half alone is no character: it stays as written.
        for half in [&br"\ud83d"[..], br"\ude00\ud83d", br"\ud83d\u0041"] {
            assert!(json.decode(half).starts_with(br"\ud"), "{half:?}");
        }
        assert_eq!(Encoding::None.rewrite(b"17", b"-17"), b"-17");
    }

    proptest::proptest! {
        /// Whatever was written and whatever is typed: it reads as typed.
        #[test]
        fn a_rewrite_reads_as_what_was_typed(
            raw in "([a-c%+&;0-9\\\\\"u]|\\\\ud83d|\\\\ude00){0,16}",
            new in "[a-c%+&;<é \\\\\"]{0,12}",
        ) {
            for e in [Encoding::UrlForm, Encoding::UrlPath, Encoding::JsonString, Encoding::Xml] {
                let out = e.rewrite(raw.as_bytes(), new.as_bytes());
                proptest::prop_assert_eq!(e.decode(&out), new.as_bytes(), "{:?}", e);
                let same = e.decode(raw.as_bytes());
                let kept = e.rewrite(raw.as_bytes(), &same);
                proptest::prop_assert_eq!(e.decode(&kept), same);
            }
        }
    }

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
    fn structural_encodings() {
        assert_eq!(
            Encoding::HeaderLine.apply(b"X-A: 1\r\nX-B: 2"),
            b"X-A: 1%0D%0AX-B: 2\r\n"
        );
        assert_eq!(Encoding::HeaderLine.apply(b" X: 1"), b"%20X: 1\r\n");
        assert_eq!(Encoding::HeaderLine.apply(b""), b"");
        let pair = |name: &str, lead: &str| Encoding::AppendPair {
            name: name.into(),
            lead: lead.into(),
        };
        assert_eq!(pair("a", "&").apply(b"x y"), b"&a=x%20y");
        assert_eq!(pair("a", "?").apply(b"k=v=w"), b"?k=v%3Dw");
        assert_eq!(pair("", "").apply(b"flag"), b"flag");
        assert_eq!(pair("a", "&").apply(b""), b"");
        assert_eq!(
            Encoding::JsonMember { comma: true }.apply(b"\"k\":1"),
            b",\"k\":1"
        );
        assert_eq!(
            Encoding::JsonMember { comma: false }.apply(b"\"k\":1"),
            b"\"k\":1"
        );
        assert_eq!(Encoding::JsonMember { comma: true }.apply(b""), b"");
    }

    #[test]
    fn serde_round_trip() {
        for e in [
            Encoding::None,
            Encoding::UrlForm,
            Encoding::url_chars("&="),
            Encoding::HeaderLine,
            Encoding::AppendPair {
                name: "a".into(),
                lead: "&".into(),
            },
            Encoding::JsonMember { comma: true },
        ] {
            let s = serde_json::to_string(&e).unwrap_or_default();
            assert_eq!(serde_json::from_str::<Encoding>(&s).ok(), Some(e));
        }
    }
}
