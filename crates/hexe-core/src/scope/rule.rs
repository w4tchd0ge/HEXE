//! One scope rule: protocol × host × port × path, each optional.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::host::{HostMatcher, NormHost, Pattern};
use super::ScopeError;
use crate::net::Scheme;

/// Which URL scheme a rule applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// `http` and `https`.
    #[default]
    Any,
    /// Plain-text HTTP only.
    Http,
    /// HTTPS only.
    Https,
}

impl Protocol {
    /// True if this accepts `scheme`.
    pub fn matches(self, scheme: Scheme) -> bool {
        match self {
            Self::Any => true,
            Self::Http => scheme == Scheme::Http,
            Self::Https => scheme == Scheme::Https,
        }
    }

    /// `any`, `http` or `https`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Http => "http",
            Self::Https => "https",
        }
    }

    fn is_any(&self) -> bool {
        *self == Self::Any
    }
}

/// Which ports a rule applies to: any, or a list of inclusive ranges.
///
/// Written as `443`, `"80,443"`, `"8000-8100"` or a mix; `""`/`"*"` is any.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum PortMatcher {
    /// Every port.
    #[default]
    Any,
    /// Ports inside any of these inclusive ranges (never empty).
    Ports(Vec<(u16, u16)>),
}

impl PortMatcher {
    /// One port.
    pub fn single(port: u16) -> Self {
        Self::Ports(vec![(port, port)])
    }

    /// True if this accepts `port`.
    pub fn matches(&self, port: u16) -> bool {
        match self {
            Self::Any => true,
            Self::Ports(r) => r.iter().any(|&(lo, hi)| (lo..=hi).contains(&port)),
        }
    }

    /// True for [`PortMatcher::Any`].
    pub fn is_any(&self) -> bool {
        matches!(self, Self::Any)
    }

    /// Builds a matcher from ranges: sorted, merged, empty input → `None`.
    pub(crate) fn from_ranges(mut ranges: Vec<(u16, u16)>) -> Option<Self> {
        ranges.sort_unstable();
        let mut out: Vec<(u16, u16)> = Vec::with_capacity(ranges.len());
        for (lo, hi) in ranges {
            match out.last_mut() {
                Some(last) if u32::from(lo) <= u32::from(last.1) + 1 => last.1 = last.1.max(hi),
                _ => out.push((lo, hi)),
            }
        }
        match out.as_slice() {
            [] => None,
            [(0, u16::MAX)] => Some(Self::Any),
            _ => Some(Self::Ports(out)),
        }
    }
}

impl FromStr for PortMatcher {
    type Err = ScopeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || ScopeError::InvalidPort(s.to_owned());
        let t = s.trim();
        if t.is_empty() || t == "*" {
            return Ok(Self::Any);
        }
        let num = |p: &str| {
            let p = p.trim();
            if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            p.parse::<u16>().map_err(|_| bad())
        };
        let mut ranges = Vec::new();
        for part in t.split(',') {
            let r = match part.split_once('-') {
                Some((a, b)) => (num(a)?, num(b)?),
                None => {
                    let p = num(part)?;
                    (p, p)
                }
            };
            if r.0 > r.1 {
                return Err(bad());
            }
            ranges.push(r);
        }
        Self::from_ranges(ranges).ok_or_else(bad)
    }
}

impl fmt::Display for PortMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => f.write_str("*"),
            Self::Ports(r) => {
                for (i, (lo, hi)) in r.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    if lo == hi {
                        write!(f, "{lo}")?;
                    } else {
                        write!(f, "{lo}-{hi}")?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl Serialize for PortMatcher {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Ports(r) => match r.as_slice() {
                [(lo, hi)] if lo == hi => s.serialize_u16(*lo),
                _ => s.collect_str(self),
            },
            Self::Any => s.collect_str(self),
        }
    }
}

impl<'de> Deserialize<'de> for PortMatcher {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Num(u64),
            Str(String),
        }
        match Raw::deserialize(d)? {
            Raw::Num(n) => u16::try_from(n)
                .map(Self::single)
                .map_err(|_| serde::de::Error::custom(ScopeError::InvalidPort(n.to_string()))),
            Raw::Str(s) => s.parse().map_err(serde::de::Error::custom),
        }
    }
}

/// Which paths a rule applies to. Matched against [`normalize_path`]'s
/// output, case-sensitively.
///
/// Written as `""`/`*` (any), `/prefix`, or `re:<regex>`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PathMatcher {
    /// Every path.
    #[default]
    Any,
    /// Paths starting with this (normalised) string; plain string prefix,
    /// so `/app` also matches `/apple`.
    Prefix(String),
    /// A regex over the whole normalised path (anchored, case-sensitive).
    Regex(Pattern),
}

impl PathMatcher {
    /// True if this accepts the already-normalised `path`.
    pub fn matches(&self, path: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Prefix(p) => path.starts_with(p.as_str()),
            Self::Regex(r) => r.is_match(path),
        }
    }

    /// True for [`PathMatcher::Any`].
    pub fn is_any(&self) -> bool {
        matches!(self, Self::Any)
    }

    /// `raw` as [`normalize_path`] reads it, provided normalising keeps its
    /// segments (only escapes change). A path whose structure changes
    /// (`.`/`..` segments, `//`, `\`, `%2e`) is refused: a rule made from
    /// it would cover something else (`/x/..` is all of `/`).
    pub fn canonical_node_path(raw: &str) -> Result<String, ScopeError> {
        let bad = || ScopeError::InvalidPath(raw.to_owned());
        if !raw.starts_with('/')
            || raw.contains(['?', '#', '\\'])
            || raw.chars().any(char::is_control)
        {
            return Err(bad());
        }
        let decoded = decode_unreserved(raw);
        let segs: Vec<&str> = decoded.split('/').skip(1).collect();
        let last = segs.len().saturating_sub(1);
        let moves =
            |(i, s): (usize, &&str)| matches!(*s, "." | "..") || (s.is_empty() && i != last);
        if segs.iter().enumerate().any(moves) {
            return Err(bad());
        }
        Ok(normalize_path(raw))
    }

    /// The site map item at `raw` and everything below it: the path
    /// itself or the path followed by `/…`, so `/app` never takes in
    /// `/apple` (a [`Prefix`](Self::Prefix) would). A path ending in `/`
    /// is a prefix; `/` (or empty) is any path. Regex metacharacters in
    /// the path are escaped. Refuses paths
    /// [`canonical_node_path`](Self::canonical_node_path) refuses.
    pub fn subtree(raw: &str) -> Result<Self, ScopeError> {
        if raw.is_empty() {
            return Ok(Self::Any);
        }
        let norm = Self::canonical_node_path(raw)?;
        if norm == "/" {
            return Ok(Self::Any);
        }
        if norm.ends_with('/') {
            return Ok(Self::Prefix(norm));
        }
        Pattern::new(&format!("{}(/.*)?", regex::escape(&norm)), false).map(Self::Regex)
    }

    /// The path a [`subtree`](Self::subtree) regex was made from (`/api`
    /// for `re:/api(/.*)?`), so views can show it as a subtree; `None` for
    /// any other matcher, including hand-written regexes that only look
    /// alike.
    pub fn subtree_root(&self) -> Option<String> {
        let Self::Regex(p) = self else {
            return None;
        };
        let escaped = p.source().strip_suffix("(/.*)?")?;
        let mut root = String::with_capacity(escaped.len());
        let mut chars = escaped.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => root.push(chars.next()?),
                c if regex_syntax_char(c) => return None,
                c => root.push(c),
            }
        }
        (Self::subtree(&root).ok().as_ref() == Some(self)).then_some(root)
    }
}

/// True for characters `regex::escape` escapes.
fn regex_syntax_char(c: char) -> bool {
    matches!(
        c,
        '\\' | '.'
            | '+'
            | '*'
            | '?'
            | '('
            | ')'
            | '|'
            | '['
            | ']'
            | '{'
            | '}'
            | '^'
            | '$'
            | '#'
            | '&'
            | '-'
            | '~'
    )
}

impl FromStr for PathMatcher {
    type Err = ScopeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.is_empty() || s == "*" {
            return Ok(Self::Any);
        }
        if let Some(re) = s.strip_prefix("re:") {
            return Pattern::new(re, false).map(Self::Regex);
        }
        if !s.starts_with('/') {
            return Err(ScopeError::InvalidPath(s.to_owned()));
        }
        if s.contains(['?', '#']) || s.chars().any(char::is_control) {
            return Err(ScopeError::InvalidPath(s.to_owned()));
        }
        match normalize_path(s).as_str() {
            "/" => Ok(Self::Any),
            p => Ok(Self::Prefix(p.to_owned())),
        }
    }
}

impl fmt::Display for PathMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => f.write_str("*"),
            Self::Prefix(p) => f.write_str(p),
            Self::Regex(r) => write!(f, "re:{}", r.source()),
        }
    }
}

impl Serialize for PathMatcher {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PathMatcher {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Canonical form of a request path for matching.
///
/// Drops the query and fragment, treats `\` as `/` (IIS does), decodes
/// `%XX` escapes of unreserved characters (and upper-cases the hex of the
/// others, so `%2f` == `%2F`), collapses empty segments (`//`) and resolves
/// `.`/`..` (clamped at the root). A trailing slash is kept. So `/./admin`,
/// `//admin`, `/x/../admin` and `/%61dmin` all become `/admin` and cannot
/// slip past an exclude. Matrix parameters (`;x=y`) and case are left alone.
///
/// Servers differ in how much further they decode; [`Scope`](super::Scope)
/// also checks the [`lenient_path`] view.
pub fn normalize_path(raw: &str) -> String {
    let raw = raw.split(['?', '#']).next().unwrap_or_default();
    resolve_segments(&decode_unreserved(&raw.replace('\\', "/")))
}

/// How the most lenient server could read a request path: every `%XX`
/// decoded (including `%2F`, `%5C`, `%25`, repeatedly, so double encoding
/// unwraps), overlong UTF-8 encodings of ASCII (`%c0%ae`) taken as that
/// ASCII, `\` as `/`, `;` matrix parameters dropped from each segment (so
/// `/..;/` is `/../`, as Tomcat reads it), then `.`/`..` resolved as in
/// [`normalize_path`]. A URL is excluded if either view matches an
/// exclude, and in scope only if both views match an include, so
/// `/public/..%2fadmin`, `/%252e%252e/admin` and `/public/..;/admin` all
/// meet an exclude of `/admin`. Case is still significant.
pub fn lenient_path(raw: &str) -> String {
    /// Rounds of percent-decoding (each unwraps one layer of encoding).
    const DECODE_ROUNDS: usize = 4;
    let raw = raw.split(['?', '#']).next().unwrap_or_default();
    let mut bytes = raw.as_bytes().to_vec();
    for _ in 0..DECODE_ROUNDS {
        let next = percent_decode_all(&bytes);
        if next == bytes {
            break;
        }
        bytes = next;
    }
    let text = String::from_utf8_lossy(&undo_overlong_ascii(&bytes)).replace('\\', "/");
    let segs: Vec<&str> = text
        .split('/')
        .map(|s| s.split(';').next().unwrap_or_default())
        .collect();
    resolve_segments(&segs.join("/"))
}

/// Decodes every well-formed `%XX` escape.
fn percent_decode_all(b: &[u8]) -> Vec<u8> {
    let hex = |j: usize| b.get(j).and_then(|c| (*c as char).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&byte) = b.get(i) {
        if byte == b'%' {
            if let (Some(h), Some(l)) = (hex(i + 1), hex(i + 2)) {
                // Two hex digits fit in a byte.
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(byte);
        i += 1;
    }
    out
}

/// Replaces overlong 2-, 3- and 4-byte UTF-8 encodings of ASCII characters
/// (invalid UTF-8 that old decoders accepted) with the ASCII byte.
fn undo_overlong_ascii(b: &[u8]) -> Vec<u8> {
    let cont = |j: usize| b.get(j).copied().filter(|c| c & 0xc0 == 0x80);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&lead) = b.get(i) {
        let decoded = match lead {
            0xc0 | 0xc1 => {
                cont(i + 1).map(|c1| (u32::from(lead & 0x1f) << 6 | u32::from(c1 & 0x3f), 2))
            }
            0xe0 => match (cont(i + 1), cont(i + 2)) {
                (Some(c1), Some(c2)) if c1 < 0x82 => {
                    Some((u32::from(c1 & 0x3f) << 6 | u32::from(c2 & 0x3f), 3))
                }
                _ => None,
            },
            0xf0 => match (cont(i + 1), cont(i + 2), cont(i + 3)) {
                (Some(0x80), Some(c2), Some(c3)) if c2 < 0x82 => {
                    Some((u32::from(c2 & 0x3f) << 6 | u32::from(c3 & 0x3f), 4))
                }
                _ => None,
            },
            _ => None,
        };
        match decoded.and_then(|(v, n)| u8::try_from(v).ok().filter(u8::is_ascii).map(|v| (v, n))) {
            Some((v, n)) => {
                out.push(v);
                i += n;
            }
            None => {
                out.push(lead);
                i += 1;
            }
        }
    }
    out
}

/// Collapses empty segments and resolves `.`/`..` (clamped at the root).
fn resolve_segments(decoded: &str) -> String {
    let mut segs: Vec<&str> = Vec::new();
    let mut trailing = false;
    for seg in decoded.split('/') {
        trailing = false;
        match seg {
            "" => trailing = true,
            "." => trailing = true,
            ".." => {
                segs.pop();
                trailing = true;
            }
            s => segs.push(s),
        }
    }
    let mut out = String::with_capacity(decoded.len() + 1);
    for s in &segs {
        out.push('/');
        out.push_str(s);
    }
    if trailing || segs.is_empty() {
        out.push('/');
    }
    out
}

fn decode_unreserved(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&byte) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|c| (*c as char).to_digit(16));
        if byte == b'%' {
            if let (Some(h), Some(l)) = (hex(i + 1), hex(i + 2)) {
                // Two hex digits fit in a byte.
                let v = (h * 16 + l) as u8;
                if v.is_ascii_alphanumeric() || matches!(v, b'-' | b'.' | b'_' | b'~') {
                    out.push(v);
                } else {
                    out.push(b'%');
                    out.extend(format!("{v:02X}").bytes());
                }
                i += 3;
                continue;
            }
        }
        out.push(byte);
        i += 1;
    }
    // Only ASCII was substituted for ASCII escapes, so the result stays UTF-8.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// One include or exclude rule. Every part defaults to "any"; a rule
/// matches a URL when all of its parts do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeRule {
    /// Disabled rules are kept but ignored.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Scheme constraint.
    #[serde(default, skip_serializing_if = "Protocol::is_any")]
    pub protocol: Protocol,
    /// Host constraint.
    #[serde(default, skip_serializing_if = "HostMatcher::is_any")]
    pub host: HostMatcher,
    /// Port constraint.
    #[serde(default, skip_serializing_if = "PortMatcher::is_any")]
    pub port: PortMatcher,
    /// Path constraint.
    #[serde(default, skip_serializing_if = "PathMatcher::is_any")]
    pub path: PathMatcher,
    /// Free-form note shown in the UI.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

impl Default for ScopeRule {
    fn default() -> Self {
        Self {
            enabled: true,
            protocol: Protocol::Any,
            host: HostMatcher::Any,
            port: PortMatcher::Any,
            path: PathMatcher::Any,
            comment: String::new(),
        }
    }
}

impl ScopeRule {
    /// An enabled rule for a host spec (see [`HostMatcher`]'s syntax).
    pub fn host(spec: &str) -> Result<Self, ScopeError> {
        Ok(Self {
            host: spec.parse()?,
            ..Self::default()
        })
    }

    /// Restricts the rule to one protocol.
    pub fn with_protocol(mut self, protocol: Protocol) -> Self {
        self.protocol = protocol;
        self
    }

    /// Restricts the rule to ports (`"443"`, `"80,8000-8100"`).
    pub fn with_ports(mut self, spec: &str) -> Result<Self, ScopeError> {
        self.port = spec.parse()?;
        Ok(self)
    }

    /// Restricts the rule to paths (`"/api"`, `"re:/v[0-9]+/.*"`).
    pub fn with_path(mut self, spec: &str) -> Result<Self, ScopeError> {
        self.path = spec.parse()?;
        Ok(self)
    }

    /// Sets `enabled`.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// True if every part accepts the URL (ignores `enabled`).
    pub(crate) fn matches(&self, scheme: Scheme, host: &NormHost, port: u16, path: &str) -> bool {
        self.protocol.matches(scheme)
            && self.port.matches(port)
            && self.host.matches(host)
            && self.path.matches(path)
    }

    /// [`matches`](Self::matches) as an exclude reads it: the host may also
    /// match through its [`v4_alias`](NormHost::v4_alias).
    pub(crate) fn matches_as_exclude(
        &self,
        scheme: Scheme,
        host: &NormHost,
        port: u16,
        path: &str,
    ) -> bool {
        self.protocol.matches(scheme)
            && self.port.matches(port)
            && self.host.matches_or_alias(host)
            && self.path.matches(path)
    }

    /// Applies to every protocol, port and path of the hosts it names.
    pub(crate) fn is_host_wide(&self) -> bool {
        self.protocol.is_any() && self.port.is_any() && self.path.is_any()
    }
}
