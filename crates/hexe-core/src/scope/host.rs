//! Host normalisation, IP ranges and host matchers.
//!
//! Normalisation mirrors the hardened tool-target rules in
//! `tools/target.rs` (G4 review): lower-case, one trailing dot stripped, IP
//! literals in canonical form, and every form a resolver or URL parser could
//! read differently (`127.1`, `0x7f.1`, `%`-escapes, zone ids, `,`, `@`,
//! whitespace, non-ASCII) refused. Hosts that fail normalisation are never
//! in scope.
//!
//! Matching is literal: no DNS is ever resolved. A hostname that resolves to
//! an in-scope IP is **not** in scope, and an IP whose reverse name is in
//! scope is not either. IPv4-mapped IPv6 addresses (`::ffff:10.0.0.1`) are
//! the same host as their IPv4 form, so excludes cannot be dodged that way.
//! IPv6 transition forms that embed an IPv4 address and may route to it
//! (IPv4-compatible, NAT64 `64:ff9b::/96`, 6to4 `2002::/16`) are distinct
//! hosts for includes, but excludes match them through their
//! [`v4_alias`](NormHost::v4_alias).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use regex::{Regex, RegexBuilder};

use super::ScopeError;

/// Longest DNS name accepted (RFC 1035, without the trailing dot).
pub const MAX_HOST_LEN: usize = 253;

/// Longest single DNS label accepted.
const MAX_LABEL_LEN: usize = 63;

/// Compiled-program size cap for user regexes (keeps hostile patterns cheap).
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// A host in canonical form: a lower-case DNS name or an IP address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NormHost {
    /// A DNS name: lower-case, no trailing dot, ASCII only.
    Name(String),
    /// An IP address; IPv4-mapped IPv6 addresses are stored as IPv4.
    Ip(IpAddr),
}

impl NormHost {
    /// Normalises a host as it appears in a URL authority, `CONNECT` line or
    /// tool target (IPv6 with or without brackets, no port).
    pub fn parse(raw: &str) -> Result<Self, ScopeError> {
        let bad = |reason: &'static str| ScopeError::InvalidHost {
            host: raw.to_owned(),
            reason,
        };
        if let Some(inner) = raw.strip_prefix('[') {
            let inner = inner
                .strip_suffix(']')
                .ok_or(bad("unterminated '[' in IPv6 host"))?;
            return inner
                .parse::<Ipv6Addr>()
                .map(|ip| Self::Ip(canonical_ip(IpAddr::V6(ip))))
                .map_err(|_| bad("bracketed host is not an IPv6 address"));
        }
        if let Ok(ip) = raw.parse::<Ipv6Addr>() {
            return Ok(Self::Ip(canonical_ip(IpAddr::V6(ip))));
        }
        host_name(raw).map_err(bad)
    }

    /// The canonical text form (IPv6 without brackets), as regexes see it.
    pub fn text(&self) -> String {
        self.to_string()
    }

    /// The IPv4 address an IPv6 transition form embeds and may route to:
    /// IPv4-compatible `::a.b.c.d`, NAT64 `64:ff9b::a.b.c.d` (RFC 6052) or
    /// 6to4 `2002:aabb:ccdd::/48` (RFC 3056). Excludes also match through
    /// this alias, so `64:ff9b::10.0.0.5` cannot dodge an exclude of
    /// `10.0.0.5`; includes never do (the alias is not the same host).
    pub fn v4_alias(&self) -> Option<Ipv4Addr> {
        match self {
            Self::Ip(IpAddr::V6(v6)) => v4_alias(*v6),
            _ => None,
        }
    }

    /// The host itself plus its [`v4_alias`](Self::v4_alias), if any.
    fn with_alias(&self) -> impl Iterator<Item = NormHost> + '_ {
        std::iter::once(self.clone()).chain(self.v4_alias().map(|a| NormHost::Ip(IpAddr::V4(a))))
    }
}

/// NAT64's well-known prefix `64:ff9b::/96`, as the top 96 bits.
const NAT64_PREFIX: u128 = 0x0064_ff9b << 96;

/// 6to4's `2002::/16`, as the top 16 bits.
const SIX_TO_FOUR_PREFIX: u128 = 0x2002 << 112;

/// First key of the IPv4 space (`::ffff:0:0/96`) in the unified key space.
const MAPPED_LO: u128 = 0xffff << 32;

/// Last key of the IPv4 space in the unified key space.
const MAPPED_HI: u128 = MAPPED_LO | 0xffff_ffff;

fn v4_alias(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let bits = v6.to_bits();
    // The `as u32` casts deliberately keep just the 32 embedded address bits.
    if bits >> 32 == 0 || bits >> 32 == NAT64_PREFIX >> 32 {
        return Some(Ipv4Addr::from_bits(bits as u32));
    }
    if bits >> 112 == SIX_TO_FOUR_PREFIX >> 112 {
        return Some(Ipv4Addr::from_bits((bits >> 80) as u32));
    }
    None
}

/// The IPv6 transition-form ranges (see [`NormHost::v4_alias`]) that alias
/// the IPv4 part of the unified-key range `lo..=hi`.
pub(crate) fn alias_ranges(lo: u128, hi: u128) -> Vec<(u128, u128)> {
    let (a, b) = (lo.max(MAPPED_LO), hi.min(MAPPED_HI));
    if a > b {
        return Vec::new();
    }
    let (a, b) = (a & 0xffff_ffff, b & 0xffff_ffff);
    vec![
        (a, b),
        (NAT64_PREFIX | a, NAT64_PREFIX | b),
        (
            SIX_TO_FOUR_PREFIX | (a << 80),
            SIX_TO_FOUR_PREFIX | (b << 80) | ((1u128 << 80) - 1),
        ),
    ]
}

impl fmt::Display for NormHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(n) => f.write_str(n),
            Self::Ip(ip) => write!(f, "{ip}"),
        }
    }
}

/// IPv4-mapped IPv6 → IPv4; everything else unchanged.
fn canonical_ip(ip: IpAddr) -> IpAddr {
    ip.to_canonical()
}

/// Validates and normalises a DNS name or dotted-quad IPv4 address
/// (mirrors `tools::target::host_name`, plus RFC 1035 length limits).
fn host_name(host: &str) -> Result<NormHost, &'static str> {
    let host = host.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    if host.is_empty() {
        return Err("host is empty");
    }
    if host.len() > MAX_HOST_LEN {
        return Err("host is longer than 253 characters");
    }
    if host.starts_with('-') {
        return Err("host must not start with '-'");
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err("host may only contain letters, digits, '.', '-' and '_' (use punycode)");
    }
    if host.split('.').any(str::is_empty) {
        return Err("host has an empty label");
    }
    if host.split('.').any(|l| l.len() > MAX_LABEL_LEN) {
        return Err("host has a label longer than 63 characters");
    }
    let last = host.rsplit('.').next().unwrap_or(host);
    let numeric_last = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
    let hex_last = last.starts_with("0x");
    if numeric_last
        || hex_last
        || host
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        // Not a DNS name, so it must be a canonical dotted quad: rejects
        // ranges (`10.0.0.1-9`) and resolver short forms (`127.1`, `0x7f.1`).
        return host
            .parse::<Ipv4Addr>()
            .map(|ip| NormHost::Ip(IpAddr::V4(ip)))
            .map_err(|_| "numeric host must be a dotted-quad IPv4 address (use CIDR for ranges)");
    }
    Ok(NormHost::Name(host.to_owned()))
}

/// Position of an address in one 128-bit space where IPv4 lives at
/// `::ffff:0:0/96`, so v4 and v6 ranges compare directly.
pub(crate) fn ip_key(ip: IpAddr) -> u128 {
    match ip {
        IpAddr::V4(v4) => v4.to_ipv6_mapped().to_bits(),
        IpAddr::V6(v6) => v6.to_bits(),
    }
}

/// Inverse of [`ip_key`] (mapped space comes back as IPv4).
pub(crate) fn ip_from_key(key: u128) -> IpAddr {
    canonical_ip(IpAddr::V6(Ipv6Addr::from_bits(key)))
}

/// A CIDR block, v4 or v6, held as its network address and prefix length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

impl IpNet {
    /// A block from any address inside it (host bits are cleared). IPv4-mapped
    /// IPv6 blocks of `/96` or longer become the IPv4 block.
    pub fn new(addr: IpAddr, prefix: u8) -> Result<Self, ScopeError> {
        let max = match addr {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        if prefix > max {
            return Err(ScopeError::InvalidCidr {
                cidr: format!("{addr}/{prefix}"),
                reason: "prefix longer than the address",
            });
        }
        let (addr, prefix) = match addr {
            IpAddr::V6(v6) if prefix >= 96 => match v6.to_ipv4_mapped() {
                Some(v4) => (IpAddr::V4(v4), prefix - 96),
                None => (addr, prefix),
            },
            _ => (addr, prefix),
        };
        let unified = Self::unified_prefix_of(addr, prefix);
        let network = ip_key(addr) & mask(unified);
        Ok(Self {
            addr: ip_from_key(network),
            prefix,
        })
    }

    /// The network address.
    pub fn addr(&self) -> IpAddr {
        self.addr
    }

    /// The prefix length, relative to the address family.
    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    fn unified_prefix_of(addr: IpAddr, prefix: u8) -> u8 {
        match addr {
            IpAddr::V4(_) => prefix.saturating_add(96),
            IpAddr::V6(_) => prefix,
        }
    }

    /// First and last address of the block in the unified key space.
    pub(crate) fn range(&self) -> (u128, u128) {
        let m = mask(Self::unified_prefix_of(self.addr, self.prefix));
        let lo = ip_key(self.addr) & m;
        (lo, lo | !m)
    }

    /// True if `ip` lies inside the block.
    pub fn contains(&self, ip: IpAddr) -> bool {
        let (lo, hi) = self.range();
        (lo..=hi).contains(&ip_key(canonical_ip(ip)))
    }

    /// True if the two blocks share at least one address.
    pub fn intersects(&self, other: &IpNet) -> bool {
        let (a, b) = self.range();
        let (c, d) = other.range();
        a <= d && c <= b
    }
}

/// Network mask with the top `prefix` bits set (prefix ≤ 128).
fn mask(prefix: u8) -> u128 {
    match prefix {
        0 => 0,
        p if p >= 128 => u128::MAX,
        p => u128::MAX << (128 - u32::from(p)),
    }
}

impl FromStr for IpNet {
    type Err = ScopeError;

    /// Parses `addr/prefix` (address: dotted quad or unbracketed IPv6).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = |reason| ScopeError::InvalidCidr {
            cidr: s.to_owned(),
            reason,
        };
        let (addr, prefix) = s.split_once('/').ok_or(bad("missing '/prefix'"))?;
        if prefix.is_empty() || prefix.len() > 3 || !prefix.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad("prefix must be a number"));
        }
        let prefix: u8 = prefix.parse().map_err(|_| bad("prefix must be a number"))?;
        // Keep the family as written: the prefix is relative to it (`new`
        // maps `::ffff:a.b.c.d/(96+n)` to `a.b.c.d/n` itself).
        let addr = match addr.parse::<Ipv6Addr>() {
            Ok(v6) => IpAddr::V6(v6),
            Err(_) => match NormHost::parse(addr) {
                Ok(NormHost::Ip(ip)) => ip,
                _ => return Err(bad("not an IP address")),
            },
        };
        Self::new(addr, prefix)
    }
}

impl fmt::Display for IpNet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

/// A regex anchored to the whole input (`\A(?:…)\z`).
///
/// The source is first compiled on its own so a pattern such as `a)|(b`
/// cannot escape the anchoring group; the engine is linear-time and the
/// compiled size is capped.
#[derive(Debug, Clone)]
pub struct Pattern {
    source: String,
    re: Regex,
}

impl Pattern {
    /// Compiles `source`, anchored to the full input.
    pub fn new(source: &str, case_insensitive: bool) -> Result<Self, ScopeError> {
        let build = |p: &str| {
            RegexBuilder::new(p)
                .case_insensitive(case_insensitive)
                .size_limit(REGEX_SIZE_LIMIT)
                .dfa_size_limit(REGEX_SIZE_LIMIT)
                .build()
        };
        let invalid = |e: regex::Error| ScopeError::InvalidRegex {
            pattern: source.to_owned(),
            reason: e.to_string(),
        };
        build(source).map_err(invalid)?;
        let re = build(&format!(r"\A(?:{source})\z")).map_err(invalid)?;
        Ok(Self {
            source: source.to_owned(),
            re,
        })
    }

    /// The pattern as written (without the anchoring).
    pub fn source(&self) -> &str {
        &self.source
    }

    /// True if the pattern matches all of `text`.
    pub fn is_match(&self, text: &str) -> bool {
        self.re.is_match(text)
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for Pattern {}

/// Which hosts a rule applies to.
///
/// Written as one string (see [`HostMatcher::from_str`]): `""`/`*` any host,
/// `re:<regex>`, `addr/prefix` CIDR, `*.example.com` wildcard, an IP, or an
/// exact name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HostMatcher {
    /// Every host.
    #[default]
    Any,
    /// Exactly this (normalised) DNS name.
    Exact(String),
    /// Strict subdomains of this name at any depth: `*.example.com` matches
    /// `a.example.com` and `a.b.example.com`, **not** `example.com` itself
    /// (add an `Exact` rule for the apex).
    Wildcard(String),
    /// A regex over the canonical host text, anchored, case-insensitive.
    Regex(Pattern),
    /// Exactly this IP address.
    Ip(IpAddr),
    /// Any address in this block.
    Cidr(IpNet),
}

impl HostMatcher {
    /// Exactly `host` (a name or an IP, brackets allowed), taken literally:
    /// unlike parsing a spec, `*`, `*.name`, `re:…` or `a/b` are refused,
    /// never read as a pattern. For hosts seen in traffic.
    pub fn literal(host: &str) -> Result<Self, ScopeError> {
        Ok(match NormHost::parse(host)? {
            NormHost::Name(n) => Self::Exact(n),
            NormHost::Ip(ip) => Self::Ip(ip),
        })
    }

    /// True if this matcher accepts `host` or its
    /// [`v4_alias`](NormHost::v4_alias): how excludes match.
    pub fn matches_or_alias(&self, host: &NormHost) -> bool {
        host.with_alias().any(|h| self.matches(&h))
    }

    /// True if this matcher accepts `host`.
    pub fn matches(&self, host: &NormHost) -> bool {
        match (self, host) {
            (Self::Any, _) => true,
            (Self::Exact(e), NormHost::Name(n)) => e == n,
            (Self::Wildcard(suffix), NormHost::Name(n)) => n
                .strip_suffix(suffix.as_str())
                .is_some_and(|head| head.len() > 1 && head.ends_with('.')),
            (Self::Regex(p), h) => p.is_match(&h.text()),
            (Self::Ip(ip), NormHost::Ip(h)) => ip == h,
            (Self::Cidr(net), NormHost::Ip(h)) => net.contains(*h),
            _ => false,
        }
    }

    /// True for [`HostMatcher::Any`].
    pub fn is_any(&self) -> bool {
        matches!(self, Self::Any)
    }
}

impl FromStr for HostMatcher {
    type Err = ScopeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if s.is_empty() || s == "*" {
            return Ok(Self::Any);
        }
        if let Some(re) = s.strip_prefix("re:") {
            return Pattern::new(re, true).map(Self::Regex);
        }
        if s.contains('/') {
            return s.parse().map(Self::Cidr);
        }
        if let Some(suffix) = s.strip_prefix("*.") {
            return match NormHost::parse(suffix)? {
                NormHost::Name(n) => Ok(Self::Wildcard(n)),
                NormHost::Ip(_) => Err(ScopeError::InvalidHost {
                    host: s.to_owned(),
                    reason: "wildcards apply to DNS names; use CIDR for IP ranges",
                }),
            };
        }
        Ok(match NormHost::parse(s)? {
            NormHost::Name(n) => Self::Exact(n),
            NormHost::Ip(ip) => Self::Ip(ip),
        })
    }
}

impl fmt::Display for HostMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => f.write_str("*"),
            Self::Exact(n) => f.write_str(n),
            Self::Wildcard(n) => write!(f, "*.{n}"),
            Self::Regex(p) => write!(f, "re:{}", p.source()),
            Self::Ip(ip) => write!(f, "{ip}"),
            Self::Cidr(net) => write!(f, "{net}"),
        }
    }
}

impl serde::Serialize for HostMatcher {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for HostMatcher {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}
