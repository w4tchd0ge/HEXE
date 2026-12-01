//! Key parts and their normalisation (design 5.5): each constructor takes
//! hostile input, never panics, and reuses the function scope and the asset
//! tables already use, so graph identity cannot disagree with them.
//!
//! | Part | Constructor | Reuses |
//! |---|---|---|
//! | host address / name | [`HostKey`] | `scope::NormHost::parse` |
//! | method | [`Method::new`] | |
//! | path | [`EndpointPath::new`] | `scope::normalize_path` |
//! | param location | [`ParamLocation::from_context`] | `insertion::Context::taxonomy` |
//! | param name | [`ParamName::new`] | |
//! | credential id, plugin key | [`Label::new`] | |

use std::fmt;
use std::net::IpAddr;

use super::key::KeyKind;
use crate::insertion::Context;
use crate::scope::{normalize_path, NormHost};

/// Longest method kept as itself; longer ones fall in the `OTHER` bucket.
pub const MAX_METHOD_LEN: usize = 16;
/// Longest normalised path, in bytes; longer paths get no endpoint entity.
pub const MAX_PATH_LEN: usize = 4096;
/// Longest parameter name, in bytes.
pub const MAX_PARAM_NAME_LEN: usize = 256;
/// Longest credential id or plugin key, in bytes.
pub const MAX_LABEL_LEN: usize = 256;

/// Why a key part was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// Not a host scope and the asset tables would accept.
    #[error("invalid host: {0}")]
    InvalidHost(String),
    /// A name where an IP address was required.
    #[error("host is not an IP address")]
    NotAnAddress,
    /// An IP address where a name was required.
    #[error("host is an IP address, not a name")]
    NotAName,
    /// Port 0.
    #[error("port 0 is not a port")]
    PortZero,
    /// A part is over its length cap.
    #[error("{what} is longer than {max} bytes")]
    TooLong {
        /// Which part.
        what: &'static str,
        /// Its cap.
        max: usize,
    },
    /// A part that may not be empty is.
    #[error("{0} is empty")]
    Empty(&'static str),
    /// A control character where none is allowed.
    #[error("{0} contains a control character")]
    Control(&'static str),
    /// A child key under a parent of the wrong kind.
    #[error("a {child:?} key cannot sit under a {parent:?} key")]
    WrongParent {
        /// The child's kind.
        child: KeyKind,
        /// The parent's kind.
        parent: KeyKind,
    },
    /// Key text that is not in canonical form.
    #[error("malformed key text: {0}")]
    Malformed(&'static str),
    /// A path whose normal form changes when normalised again (nested
    /// escapes such as `%%361`): it gets no endpoint entity, so a key is
    /// always a fixed point and graph and scope read the same path.
    #[error("path does not settle under normalisation")]
    UnstablePath,
}

/// A host's identity: a canonical IP address or a validated DNS name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostKey(HostRepr);

/// Addresses sort before names, so a host's primary key is its address.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum HostRepr {
    Ip(IpAddr),
    Name(String),
}

impl HostKey {
    /// Normalises a host as written in a URL authority or tool target: an
    /// address (IPv6 with or without brackets, zone id dropped, IPv4-mapped
    /// IPv6 folded to IPv4) or a name (lower-cased, one trailing dot removed).
    ///
    /// A name is accepted exactly when the scope accepts it
    /// (`scope::NormHost`), so traffic to an in-scope host such as
    /// `my_app.corp.local` (`_` is common on internal networks) gets a host
    /// entity. Strict LDH validation (`assets::validate::hostname`) is a
    /// property of a *name of an address-keyed host* (the `validated` flag
    /// that allows aliasing), not of graph identity. The scope's charset
    /// (letters, digits, `.`, `-`, `_`) holds no `/`, `:` or space, so the
    /// durable text form stays unambiguous.
    pub fn parse(raw: &str) -> Result<Self, KeyError> {
        let host = NormHost::parse(strip_zone(raw).as_ref())
            .map_err(|e| KeyError::InvalidHost(e.to_string()))?;
        Ok(match host {
            NormHost::Ip(ip) => Self::from_ip(ip),
            NormHost::Name(name) => Self(HostRepr::Name(name)),
        })
    }

    /// As [`Self::parse`], refusing a name.
    pub fn address(raw: &str) -> Result<Self, KeyError> {
        let key = Self::parse(raw)?;
        key.ip().map(|_| key.clone()).ok_or(KeyError::NotAnAddress)
    }

    /// As [`Self::parse`], refusing an address.
    pub fn name(raw: &str) -> Result<Self, KeyError> {
        let key = Self::parse(raw)?;
        match key.0 {
            HostRepr::Name(_) => Ok(key),
            HostRepr::Ip(_) => Err(KeyError::NotAName),
        }
    }

    /// An address key; IPv4-mapped IPv6 is folded to IPv4 (the same
    /// `IpAddr::to_canonical` the scope's `canonical_ip` applies).
    pub fn from_ip(ip: IpAddr) -> Self {
        Self(HostRepr::Ip(ip.to_canonical()))
    }

    /// The address, for an address key.
    pub fn ip(&self) -> Option<IpAddr> {
        match &self.0 {
            HostRepr::Ip(ip) => Some(*ip),
            HostRepr::Name(_) => None,
        }
    }

    /// The name, for a name key.
    pub fn dns_name(&self) -> Option<&str> {
        match &self.0 {
            HostRepr::Name(name) => Some(name),
            HostRepr::Ip(_) => None,
        }
    }
}

impl fmt::Display for HostKey {
    /// `ip:<address>` or `name:<name>` (the durable text form's host part).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            HostRepr::Ip(ip) => write!(f, "ip:{ip}"),
            HostRepr::Name(name) => write!(f, "name:{name}"),
        }
    }
}

/// Drops the zone id of an IPv6 literal (`fe80::1%eth0`, bracketed or not).
fn strip_zone(raw: &str) -> std::borrow::Cow<'_, str> {
    let body = raw
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .unwrap_or(raw);
    match body.split_once('%') {
        Some((addr, _zone)) if addr.contains(':') => addr.to_owned().into(),
        _ => raw.into(),
    }
}

/// A request method: the bytes as sent when they are a valid token of at
/// most [`MAX_METHOD_LEN`] bytes, else the bucket `OTHER`. Case is kept.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Method {
    len: u8,
    bytes: [u8; MAX_METHOD_LEN],
}

impl Method {
    /// The bucket for anything that is not a short valid token.
    pub const OTHER: &'static str = "OTHER";

    /// Normalises a method as sent. Never fails: see [`Self::OTHER`].
    pub fn new(raw: &[u8]) -> Self {
        let raw = if is_token(raw) && raw.len() <= MAX_METHOD_LEN {
            raw
        } else {
            Self::OTHER.as_bytes()
        };
        let mut bytes = [0u8; MAX_METHOD_LEN];
        for (slot, b) in bytes.iter_mut().zip(raw) {
            *slot = *b;
        }
        Self {
            // At most 16, checked above.
            len: raw.len() as u8,
            bytes,
        }
    }

    /// "Any method" (`*`): the root endpoint cookies hang under.
    pub fn any() -> Self {
        Self::new(b"*")
    }

    /// The method text.
    pub fn as_str(&self) -> &str {
        let used = self.bytes.get(..usize::from(self.len)).unwrap_or_default();
        // Token characters are ASCII, so this never falls back.
        std::str::from_utf8(used).unwrap_or(Self::OTHER)
    }
}

impl fmt::Debug for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Method({})", self.as_str())
    }
}

/// RFC 9110 `token`: one or more `tchar`.
fn is_token(raw: &[u8]) -> bool {
    !raw.is_empty()
        && raw.iter().all(|b| {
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
        })
}

/// Writes `byte` as `\xNN` (upper-case hex).
fn push_escape(out: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push_str("\\x");
    for nibble in [byte >> 4, byte & 0x0f] {
        out.push(HEX.get(usize::from(nibble)).copied().unwrap_or(b'0') as char);
    }
}

/// Reverses [`push_escape`]: `None` for a backslash that is not `\xNN`.
pub(super) fn unescape(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b != b'\\' {
            out.push(b);
            i += 1;
            continue;
        }
        if bytes.get(i + 1) != Some(&b'x') {
            return None;
        }
        // Two hex digits fit in a byte.
        out.push((hex(i + 2)? * 16 + hex(i + 3)?) as u8);
        i += 4;
    }
    Some(out)
}

/// A normalised request path (design 5.5, row "Path"). Always starts with
/// `/`, never holds a control character, `?` or `#`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EndpointPath(String);

impl EndpointPath {
    /// Normalises a request path as sent (query and fragment are dropped).
    ///
    /// UTF-8 paths go through `scope::normalize_path`; control characters
    /// left in the result are written `\xNN`. A path that is not UTF-8
    /// cannot be normalised as text and is keyed by its escaped display
    /// form: invalid bytes, control characters and `\` as `\xNN`.
    pub fn new(raw: &[u8]) -> Result<Self, KeyError> {
        let end = raw
            .iter()
            .position(|b| matches!(b, b'?' | b'#'))
            .unwrap_or(raw.len());
        let raw = raw.get(..end).unwrap_or_default();
        // Normalising never grows a path, so refuse hostile sizes up front.
        if raw.len() > MAX_PATH_LEN {
            return Err(KeyError::TooLong {
                what: "path",
                max: MAX_PATH_LEN,
            });
        }
        let mut out = String::with_capacity(raw.len() + 1);
        match std::str::from_utf8(raw) {
            Ok(text) => {
                // `normalize_path` is one pass: nested escapes (`%%361` →
                // `%61`) would normalise again to something else. Such a
                // path is refused, so every key is a fixed point and text
                // read back from a key can never name a second entity.
                let normal = normalize_path(text);
                if normalize_path(&normal) != normal {
                    return Err(KeyError::UnstablePath);
                }
                for c in normal.chars() {
                    escape_char(&mut out, c, false);
                }
            }
            Err(_) => {
                if raw.first() != Some(&b'/') {
                    out.push('/');
                }
                for chunk in raw.utf8_chunks() {
                    for c in chunk.valid().chars() {
                        escape_char(&mut out, c, true);
                    }
                    for b in chunk.invalid() {
                        push_escape(&mut out, *b);
                    }
                }
            }
        }
        if out.len() > MAX_PATH_LEN {
            return Err(KeyError::TooLong {
                what: "path",
                max: MAX_PATH_LEN,
            });
        }
        Ok(Self(out))
    }

    /// Reads a path from the durable key text, accepting exactly what
    /// [`Self::new`] writes: the form checks (a leading `/`, no control
    /// character, `?` or `#`, no `\` other than an upper-case `\xNN`), then
    /// the escapes are undone and the bytes normalised again, which must
    /// give the text back. So `/a/../b` or `/%61` (never written: they
    /// normalise to `/b` and `/a`) cannot name a second entity.
    pub fn from_canonical(text: &str) -> Result<Self, KeyError> {
        if !text.starts_with('/') {
            return Err(KeyError::Malformed("path does not start with '/'"));
        }
        if text.len() > MAX_PATH_LEN {
            return Err(KeyError::TooLong {
                what: "path",
                max: MAX_PATH_LEN,
            });
        }
        if text
            .chars()
            .any(|c| c.is_control() || matches!(c, '?' | '#'))
        {
            return Err(KeyError::Malformed(
                "path holds a control character, '?' or '#'",
            ));
        }
        let bytes = text.as_bytes();
        let upper_hex = |i: usize| {
            bytes
                .get(i)
                .is_some_and(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(b))
        };
        for (i, b) in bytes.iter().enumerate() {
            if *b == b'\\'
                && !(bytes.get(i + 1) == Some(&b'x') && upper_hex(i + 2) && upper_hex(i + 3))
            {
                return Err(KeyError::Malformed("bad escape in path"));
            }
        }
        let bytes = unescape(text).ok_or(KeyError::Malformed("bad escape in path"))?;
        match Self::new(&bytes) {
            Ok(path) if path.0 == text => Ok(path),
            _ => Err(KeyError::Malformed("path is not in normal form")),
        }
    }

    /// The root path `/`.
    pub fn root() -> Self {
        Self("/".to_owned())
    }

    /// The normalised path.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Pushes `c`, escaping control characters (and `\` when asked) per byte.
fn escape_char(out: &mut String, c: char, escape_backslash: bool) {
    if c.is_control() || (escape_backslash && c == '\\') {
        let mut buf = [0u8; 4];
        for b in c.encode_utf8(&mut buf).bytes() {
            push_escape(out, b);
        }
    } else {
        out.push(c);
    }
}

/// Where a parameter lives: the first segments of the insertion taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ParamLocation {
    /// URL query string (`param.*`).
    Query,
    /// URL-encoded form body (`body.form.*`).
    Form,
    /// JSON body (`body.json.*`).
    Json,
    /// Multipart body (`body.multipart.*`).
    Multipart,
    /// XML body (`body.xml.*`).
    Xml,
    /// Cookie (`cookie.*`).
    Cookie,
}

impl ParamLocation {
    /// Every location.
    pub const ALL: [Self; 6] = [
        Self::Query,
        Self::Form,
        Self::Json,
        Self::Multipart,
        Self::Xml,
        Self::Cookie,
    ];

    /// Stable lower-case name (also the key text).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Form => "form",
            Self::Json => "json",
            Self::Multipart => "multipart",
            Self::Xml => "xml",
            Self::Cookie => "cookie",
        }
    }

    /// Inverse of [`Self::as_str`].
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.as_str() == text)
    }

    /// The location of an insertion point, read from its taxonomy label.
    /// `None` for contexts that are not parameters (path, headers, …).
    pub fn from_context(context: &Context) -> Option<Self> {
        let label = context.taxonomy();
        let base = label.split(':').next().unwrap_or_default();
        let mut segments = base.split('.');
        match (segments.next()?, segments.next()) {
            ("param", _) => Some(Self::Query),
            ("cookie", _) => Some(Self::Cookie),
            ("body", Some("form")) => Some(Self::Form),
            ("body", Some("json")) => Some(Self::Json),
            ("body", Some("multipart")) => Some(Self::Multipart),
            ("body", Some("xml")) => Some(Self::Xml),
            _ => None,
        }
    }
}

/// A parameter name: exact bytes, case-sensitive (design 5.5).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParamName(Box<[u8]>);

impl ParamName {
    /// Normalises a name as it appears in the request: percent-decoded once
    /// for `query` and `form`; a JSON path has its array indices replaced by
    /// `[]`; other locations keep their bytes. An empty name is a name.
    pub fn new(location: ParamLocation, raw: &[u8]) -> Result<Self, KeyError> {
        let name = match location {
            ParamLocation::Query | ParamLocation::Form => percent_decode_once(raw),
            ParamLocation::Json => drop_array_indices(raw),
            _ => raw.to_vec(),
        };
        Self::exact(name)
    }

    /// A name from bytes that are already normalised.
    fn exact(name: Vec<u8>) -> Result<Self, KeyError> {
        if name.len() > MAX_PARAM_NAME_LEN {
            return Err(KeyError::TooLong {
                what: "parameter name",
                max: MAX_PARAM_NAME_LEN,
            });
        }
        Ok(Self(name.into_boxed_slice()))
    }

    /// The name bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The name with everything but printable ASCII (and `\`) as `\xNN`.
    pub fn escaped(&self) -> String {
        let mut out = String::with_capacity(self.0.len());
        for &b in self.0.iter() {
            if b.is_ascii_graphic() && b != b'\\' {
                out.push(b as char);
            } else {
                push_escape(&mut out, b);
            }
        }
        out
    }

    /// Reads [`Self::escaped`] back; a non-canonical spelling is refused.
    pub fn from_escaped(text: &str) -> Result<Self, KeyError> {
        let bytes = unescape(text).ok_or(KeyError::Malformed("bad escape in parameter name"))?;
        let name = Self::exact(bytes)?;
        if name.escaped() == text {
            Ok(name)
        } else {
            Err(KeyError::Malformed("parameter name is not in escaped form"))
        }
    }
}

/// Decodes every well-formed `%XX` once; anything else is kept as sent.
fn percent_decode_once(raw: &[u8]) -> Vec<u8> {
    let hex = |i: usize| raw.get(i).and_then(|b| (*b as char).to_digit(16));
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        if b == b'%' {
            if let (Some(h), Some(l)) = (hex(i + 1), hex(i + 2)) {
                // Two hex digits fit in a byte.
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// `items[12].id` → `items[].id`: one key for every element of an array.
fn drop_array_indices(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        out.push(b);
        i += 1;
        if b != b'[' {
            continue;
        }
        let digits = raw
            .get(i..)
            .unwrap_or_default()
            .iter()
            .take_while(|d| d.is_ascii_digit())
            .count();
        if digits > 0 && raw.get(i + digits) == Some(&b']') {
            i += digits;
        }
    }
    out
}

/// A credential id or plugin key: non-empty text without control
/// characters, at most [`MAX_LABEL_LEN`] bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Label(String);

impl Label {
    /// Validates `text` (it is not altered).
    pub fn new(text: &str) -> Result<Self, KeyError> {
        if text.is_empty() {
            return Err(KeyError::Empty("label"));
        }
        if text.len() > MAX_LABEL_LEN {
            return Err(KeyError::TooLong {
                what: "label",
                max: MAX_LABEL_LEN,
            });
        }
        if text.chars().any(char::is_control) {
            return Err(KeyError::Control("label"));
        }
        Ok(Self(text.to_owned()))
    }

    /// The label text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
