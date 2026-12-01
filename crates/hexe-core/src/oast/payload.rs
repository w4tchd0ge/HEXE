//! Payload ids, the id generator, and the injectable [`Payload`] string.
//!
//! # Label layout
//!
//! A payload's DNS label is `<correlation><nonce>[<custom>]`:
//!
//! | part        | length | alphabet            | source                                   |
//! |-------------|--------|---------------------|------------------------------------------|
//! | correlation | 20     | `0-9a-v` (xid)      | SHA-256 of the client's secret key       |
//! | nonce       | 13     | `a-z2-7` (base32)   | keyed permutation of counter + CSPRNG    |
//! | custom      | 0..=16 | `a-z0-9`            | caller's custom data, lower-cased        |
//!
//! The 33-char id has a fixed length, so the label splits without a
//! separator: the first 33 chars are the [`PayloadId`], anything after is
//! custom data. At most 49 chars, well inside the 63-char label limit. A server
//! (K3) groups hits by the 20-char correlation prefix and needs no prior
//! registration; the 20 + 13 split also matches interactsh's default
//! correlation-id / nonce lengths so K2 can reuse the layout.
//!
//! Some servers only attribute a label of exactly 33 chars: the public
//! interactsh servers record nothing for `<id><custom>`. Payloads for them
//! carry custom data as its own label in front instead,
//! `<custom>.<id>.<domain>` ([`CustomDataPlacement::Subdomain`]).
//!
//! Custom data is lower-cased at generation: hostnames are case-insensitive
//! (and resolvers may randomise case), so only a lower-case marker survives
//! the round trip through DNS unchanged.

use std::fmt;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};

use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use super::key::CorrelationId;
use super::OastError;

/// Length of the correlation-id prefix of a payload id.
pub const CORRELATION_LEN: usize = 20;
/// Length of the per-payload nonce.
pub const NONCE_LEN: usize = 13;
/// Total payload id length.
pub const ID_LEN: usize = CORRELATION_LEN + NONCE_LEN;
/// Maximum custom-data length.
pub const MAX_CUSTOM_DATA_LEN: usize = 16;
/// Maximum DNS label length (RFC 1035).
pub const MAX_LABEL_LEN: usize = 63;

const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
/// RFC 4648 "base32hex", lower-case: the alphabet of `rs/xid` ids.
const BASE32HEX: &[u8; 32] = b"0123456789abcdefghijklmnopqrstuv";

/// Encodes bytes as unpadded lower-case base32 (`a-z2-7`), MSB first.
pub(crate) fn encode_base32(bytes: &[u8]) -> String {
    encode_with(BASE32, bytes)
}

/// Encodes bytes as unpadded lower-case base32hex (`0-9a-v`), MSB first.
/// Twelve bytes give a 20-char string in `rs/xid`'s text form (the last
/// char carries one bit, so it is `0` or `g`).
pub(crate) fn encode_base32hex(bytes: &[u8]) -> String {
    encode_with(BASE32HEX, bytes)
}

fn encode_with(alphabet: &[u8; 32], bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 8 / 5 + 1);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(alphabet[((acc >> bits) & 31) as usize]));
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(alphabet[((acc << (5 - bits)) & 31) as usize]));
    }
    out
}

fn is_label_char(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit()
}

/// The unique id of one payload: 33 lower-case `a-z0-9` chars.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PayloadId(String);

impl PayloadId {
    /// Parses an id; ASCII case is folded, anything but 33 `a-z0-9` chars is rejected.
    pub fn parse(s: &str) -> Result<Self, OastError> {
        let lower = s.to_ascii_lowercase();
        if lower.len() != ID_LEN || !lower.bytes().all(is_label_char) {
            return Err(OastError::InvalidPayloadId(s.chars().take(80).collect()));
        }
        Ok(Self(lower))
    }

    /// The id as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The correlation-id prefix (identifies the owning client key).
    pub fn correlation(&self) -> &str {
        self.0.get(..CORRELATION_LEN).unwrap_or_default()
    }

    /// The per-payload nonce suffix.
    pub fn nonce(&self) -> &str {
        self.0.get(CORRELATION_LEN..).unwrap_or_default()
    }

    /// Whether this id was generated under `correlation`.
    pub fn belongs_to(&self, correlation: &CorrelationId) -> bool {
        self.correlation() == correlation.as_str()
    }
}

impl TryFrom<String> for PayloadId {
    type Error = OastError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::parse(&s)
    }
}

impl From<PayloadId> for String {
    fn from(id: PayloadId) -> Self {
        id.0
    }
}

impl fmt::Display for PayloadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why custom data was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CustomDataError {
    /// More than [`MAX_CUSTOM_DATA_LEN`] characters.
    #[error("custom data is {len} characters; at most 16 are allowed")]
    TooLong {
        /// Length in chars.
        len: usize,
    },
    /// A character outside ASCII `A-Za-z0-9`.
    #[error("custom data may only contain ASCII letters and digits (found {ch:?} at {index})")]
    InvalidChar {
        /// Char index.
        index: usize,
        /// The offending character.
        ch: char,
    },
}

/// Validates and normalises custom data: ≤16 ASCII alphanumerics, lower-cased.
/// An empty string means "no custom data" and yields `None`.
pub fn validate_custom_data(custom: Option<&str>) -> Result<Option<String>, CustomDataError> {
    let Some(custom) = custom else {
        return Ok(None);
    };
    if let Some((index, ch)) = custom
        .chars()
        .enumerate()
        .find(|(_, c)| !c.is_ascii_alphanumeric())
    {
        return Err(CustomDataError::InvalidChar { index, ch });
    }
    // All ASCII from here, so byte length == char length.
    if custom.len() > MAX_CUSTOM_DATA_LEN {
        return Err(CustomDataError::TooLong { len: custom.len() });
    }
    if custom.is_empty() {
        return Ok(None);
    }
    Ok(Some(custom.to_ascii_lowercase()))
}

/// Generates collision-free, unguessable payload ids for one client.
///
/// Each nonce is a 64-bit keyed permutation (4-round Feistel over
/// HMAC-SHA256, per-instance random key) of `counter || 32 random bits`, plus
/// one more random bit on top. The counter makes ids from one generator
/// distinct by construction (a permutation is injective); the permutation key
/// and the random bits make them unpredictable to anyone who has seen others.
/// After 2^32 ids the generator refuses with [`OastError::IdSpaceExhausted`].
pub struct IdGenerator {
    correlation: CorrelationId,
    prp_key: hmac::Key,
    counter: AtomicU64,
    rng: SystemRandom,
}

impl fmt::Debug for IdGenerator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdGenerator")
            .field("correlation", &self.correlation)
            .field("issued", &self.counter.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl IdGenerator {
    /// A generator for ids under `correlation`.
    pub fn new(correlation: CorrelationId) -> Result<Self, OastError> {
        let rng = SystemRandom::new();
        let prp_key = hmac::Key::generate(hmac::HMAC_SHA256, &rng).map_err(|_| OastError::Rng)?;
        Ok(Self {
            correlation,
            prp_key,
            counter: AtomicU64::new(0),
            rng,
        })
    }

    /// The correlation id every generated id starts with.
    pub fn correlation(&self) -> &CorrelationId {
        &self.correlation
    }

    /// The next id.
    pub fn next_id(&self) -> Result<PayloadId, OastError> {
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let counter = u32::try_from(n).map_err(|_| OastError::IdSpaceExhausted)?;
        let mut rand = [0u8; 5];
        self.rng.fill(&mut rand).map_err(|_| OastError::Rng)?;
        let [r0, r1, r2, r3, top] = rand;
        let block = (u64::from(counter) << 32) | u64::from(u32::from_be_bytes([r0, r1, r2, r3]));
        let permuted = self.permute(block);
        let value = (u128::from(top & 1) << 64) | u128::from(permuted);
        let mut id = String::with_capacity(ID_LEN);
        id.push_str(self.correlation.as_str());
        for i in (0..NONCE_LEN).rev() {
            id.push(char::from(BASE32[((value >> (5 * i)) & 31) as usize]));
        }
        Ok(PayloadId(id))
    }

    /// 4-round balanced Feistel network over 32-bit halves.
    fn permute(&self, block: u64) -> u64 {
        let mut left = (block >> 32) as u32;
        let mut right = block as u32;
        for round in 0u8..4 {
            let [a, b, c, d] = right.to_be_bytes();
            let tag = hmac::sign(&self.prp_key, &[round, a, b, c, d]);
            let f = match tag.as_ref() {
                [w, x, y, z, ..] => u32::from_be_bytes([*w, *x, *y, *z]),
                // SHA-256 tags are 32 bytes; unreachable but harmless.
                _ => 0,
            };
            (left, right) = (right, left ^ f);
        }
        (u64::from(left) << 32) | u64::from(right)
    }
}

/// Where an oracle server lives.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServerLocation {
    /// Domain name (lower-case, no trailing dot) or literal IP.
    pub address: String,
    /// `true` if `address` is a literal IP rather than a domain.
    pub is_literal_ip: bool,
}

impl ServerLocation {
    /// Builds a location, normalising case and a trailing dot and detecting IP literals.
    pub fn new(address: &str) -> Self {
        let trimmed = address.trim().trim_end_matches('.');
        let unbracketed = trimmed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed);
        match unbracketed.parse::<IpAddr>() {
            Ok(ip) => Self {
                address: ip.to_string(),
                is_literal_ip: true,
            },
            Err(_) => Self {
                address: trimmed.to_ascii_lowercase(),
                is_literal_ip: false,
            },
        }
    }
}

impl fmt::Display for ServerLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_literal_ip && self.address.contains(':') {
            write!(f, "[{}]", self.address)
        } else {
            f.write_str(&self.address)
        }
    }
}

/// Options for [`super::OastClient::generate_payload`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PayloadOptions {
    /// Produce the bare label (no `.server-domain` suffix).
    pub without_server_location: bool,
}

/// Where a payload carries its custom data.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomDataPlacement {
    /// Appended to the id in the same label: `<id><custom>`.
    #[default]
    Suffix,
    /// A separate label in front of the id: `<custom>.<id>` (for servers
    /// that only attribute 33-char labels, such as interactsh).
    Subdomain,
}

/// A generated payload: an id, optional custom data, and the server it targets.
///
/// `Display` yields the string to inject:
/// - domain server: `<id><custom>.<domain>`
/// - literal-IP server: `<ip>/<id><custom>` (an IP has no subdomains, so the
///   label travels in the HTTP path; IPv6 is bracketed)
/// - no server: the bare label `<id><custom>`
///
/// With [`CustomDataPlacement::Subdomain`], `<id><custom>` reads
/// `<custom>.<id>` in each form.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "PayloadRepr", into = "PayloadRepr")]
pub struct Payload {
    id: PayloadId,
    custom_data: Option<String>,
    server: Option<ServerLocation>,
    placement: CustomDataPlacement,
}

#[derive(Serialize, Deserialize)]
struct PayloadRepr {
    id: PayloadId,
    custom_data: Option<String>,
    server: Option<ServerLocation>,
    #[serde(default)]
    placement: CustomDataPlacement,
}

impl TryFrom<PayloadRepr> for Payload {
    type Error = OastError;
    fn try_from(r: PayloadRepr) -> Result<Self, Self::Error> {
        Ok(Payload::new(r.id, r.custom_data.as_deref(), r.server)?.with_placement(r.placement))
    }
}

impl From<Payload> for PayloadRepr {
    fn from(p: Payload) -> Self {
        Self {
            id: p.id,
            custom_data: p.custom_data,
            server: p.server,
            placement: p.placement,
        }
    }
}

impl Payload {
    /// Builds a payload, validating (and lower-casing) custom data.
    pub fn new(
        id: PayloadId,
        custom_data: Option<&str>,
        server: Option<ServerLocation>,
    ) -> Result<Self, OastError> {
        let custom_data = validate_custom_data(custom_data)?;
        Ok(Self {
            id,
            custom_data,
            server,
            placement: CustomDataPlacement::Suffix,
        })
    }

    /// The same payload with custom data placed as `placement` says.
    pub fn with_placement(mut self, placement: CustomDataPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Where the custom data goes.
    pub fn placement(&self) -> CustomDataPlacement {
        self.placement
    }

    /// The payload id.
    pub fn id(&self) -> &PayloadId {
        &self.id
    }

    /// The (lower-cased) custom data, if any.
    pub fn custom_data(&self) -> Option<&str> {
        self.custom_data.as_deref()
    }

    /// The server this payload targets; `None` for bare-label payloads.
    pub fn server(&self) -> Option<&ServerLocation> {
        self.server.as_ref()
    }

    /// The DNS label: id followed by custom data (`<custom>.<id>`, two
    /// labels, for [`CustomDataPlacement::Subdomain`]).
    pub fn label(&self) -> String {
        match (&self.custom_data, self.placement) {
            (None, _) => self.id.0.clone(),
            (Some(c), CustomDataPlacement::Suffix) => format!("{}{c}", self.id.0),
            (Some(c), CustomDataPlacement::Subdomain) => format!("{c}.{}", self.id.0),
        }
    }

    /// Splits a single label into id and custom data. Case-insensitive.
    pub fn parse_label(label: &str) -> Option<(PayloadId, Option<String>)> {
        let label = label.to_ascii_lowercase();
        if label.len() < ID_LEN
            || label.len() > ID_LEN + MAX_CUSTOM_DATA_LEN
            || !label.bytes().all(is_label_char)
        {
            return None;
        }
        let (id, custom) = label.split_at(ID_LEN);
        let custom = (!custom.is_empty()).then(|| custom.to_owned());
        Some((PayloadId(id.to_owned()), custom))
    }

    /// Extracts the payload from an observed hostname under `server_domain`.
    ///
    /// Only ASCII case is folded, and no IDNA mapping is done: configure an
    /// IDN server domain in A-label (punycode) form, as it appears on the
    /// wire. Tolerates `userinfo@`,
    /// a trailing dot, a `:port` suffix, and extra
    /// subdomains in front (`foo.<label>.<domain>`). The payload label is the
    /// one immediately left of the server domain. Returns `None` for hosts
    /// outside the domain, for IP-literal server "domains", and for labels
    /// that are not payloads.
    pub fn parse_from_host(host: &str, server_domain: &str) -> Option<(PayloadId, Option<String>)> {
        let host = normalize_host(host)?;
        let domain = normalize_host(server_domain)?;
        if domain.is_empty() || domain.parse::<IpAddr>().is_ok() {
            return None;
        }
        let prefix = host.strip_suffix(domain.as_str())?.strip_suffix('.')?;
        let label = prefix.rsplit('.').next()?;
        Self::parse_label(label)
    }

    /// Like [`parse_from_host`](Self::parse_from_host) for the
    /// [`CustomDataPlacement::Subdomain`] layout: the label left of the
    /// server domain must be exactly a payload id, and the label left of
    /// that, if it is valid custom data, is the custom data. `None` when the
    /// id label carries a suffix (use `parse_from_host` for that layout).
    ///
    /// Any extra subdomain a target puts in front of a payload without
    /// custom data reads as custom data; the layout cannot tell them apart.
    pub fn parse_from_host_subdomain(
        host: &str,
        server_domain: &str,
    ) -> Option<(PayloadId, Option<String>)> {
        let host = normalize_host(host)?;
        let domain = normalize_host(server_domain)?;
        if domain.is_empty() || domain.parse::<IpAddr>().is_ok() {
            return None;
        }
        let prefix = host.strip_suffix(domain.as_str())?.strip_suffix('.')?;
        let mut labels = prefix.rsplit('.');
        let (id, suffix) = Self::parse_label(labels.next()?)?;
        if suffix.is_some() {
            return None;
        }
        let custom = labels
            .next()
            .and_then(|l| validate_custom_data(Some(l)).ok().flatten());
        Some((id, custom))
    }

    /// Finds the payload in a payload string as produced by `Display`
    /// (`label.domain`, `ip/label`, bare label, or with extra prefixes) or
    /// embedded in a larger string such as a URL (`http://ip/label/x?q=1`):
    /// the first maximal run of ASCII alphanumerics that parses as a payload
    /// label.
    pub fn parse_any(s: &str) -> Option<(PayloadId, Option<String>)> {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .find_map(Self::parse_label)
    }
}

/// Lower-cases a host and strips `userinfo@`, a trailing dot and a `:port`.
/// `None` for a bracketed IPv6 literal (never a payload host).
fn normalize_host(host: &str) -> Option<String> {
    let host = host.trim();
    // `@` never occurs in a hostname; anything before the last one is userinfo.
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    if host.starts_with('[') {
        return None;
    }
    let host = match host.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    };
    Some(host.trim_end_matches('.').to_ascii_lowercase())
}

impl fmt::Display for Payload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = self.label();
        match &self.server {
            None => f.write_str(&label),
            Some(s) if s.is_literal_ip => write!(f, "{s}/{label}"),
            Some(s) => write!(f, "{label}.{}", s.address),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oast::SecretKey;
    use proptest::prelude::*;
    use std::collections::HashSet;

    fn generator() -> IdGenerator {
        IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap()
    }

    #[test]
    fn base32_encoding() {
        assert_eq!(encode_base32(b""), "");
        assert_eq!(encode_base32(b"f"), "my");
        assert_eq!(encode_base32(b"foobar"), "mzxw6ytboi");
    }

    #[test]
    fn base32hex_encoding_matches_rfc4648_and_xid() {
        assert_eq!(encode_base32hex(b"foobar"), "cpnmuoj1e8");
        // The example id from the rs/xid README and its 12 bytes.
        let xid = [
            0x4d, 0x88, 0xe1, 0x5b, 0x60, 0xf4, 0x86, 0xe4, 0x28, 0x41, 0x2d, 0xc9,
        ];
        assert_eq!(encode_base32hex(&xid), "9m4e2mr0ui3e8a215n4g");
    }

    /// Inverse of [`IdGenerator::permute`] (test-only): proves the
    /// implementation is a bijection, not just injective on a sample.
    fn unpermute(g: &IdGenerator, block: u64) -> u64 {
        let mut left = (block >> 32) as u32;
        let mut right = block as u32;
        for round in (0u8..4).rev() {
            let [a, b, c, d] = left.to_be_bytes();
            let tag = hmac::sign(&g.prp_key, &[round, a, b, c, d]);
            let f = u32::from_be_bytes(tag.as_ref()[..4].try_into().unwrap());
            (left, right) = (right ^ f, left);
        }
        (u64::from(left) << 32) | u64::from(right)
    }

    /// Decodes a nonce back to its 65-bit value.
    fn nonce_value(id: &PayloadId) -> u128 {
        id.nonce().bytes().fold(0u128, |acc, c| {
            let digit = BASE32.iter().position(|&b| b == c).unwrap() as u128;
            (acc << 5) | digit
        })
    }

    #[test]
    fn permutation_inverts_on_random_blocks() {
        let g = generator();
        let rng = SystemRandom::new();
        for _ in 0..10_000 {
            let mut b = [0u8; 8];
            rng.fill(&mut b).unwrap();
            let block = u64::from_be_bytes(b);
            assert_eq!(unpermute(&g, g.permute(block)), block);
        }
    }

    /// Within one generator uniqueness holds by construction: the counter is
    /// the high half of the permutation input and the permutation is a
    /// bijection (`permutation_inverts_on_random_blocks`). So rather than
    /// brute-forcing a million ids (~20 s in debug), decode each id back to
    /// its counter, which proves the construction on every id issued.
    #[test]
    fn ids_decode_to_their_counter_and_are_unique() {
        let g = generator();
        let mut seen = HashSet::with_capacity(100_000);
        for n in 0..100_000u64 {
            let id = g.next_id().unwrap();
            let value = nonce_value(&id);
            assert!(value >> 64 <= 1, "nonce exceeds 65 bits");
            let block = unpermute(&g, value as u64);
            assert_eq!(block >> 32, n, "counter not recoverable from id");
            assert!(seen.insert(id.0), "duplicate id");
        }
    }

    /// A restored client (same key, so same correlation; counter restarts at
    /// 0) must not re-issue an id from an earlier session. Each session draws
    /// a fresh 256-bit permutation key, so (1) the two sessions' permutations
    /// are unrelated and (2) a cross-session collision has probability about
    /// N*M / 2^64 (~1e-10 here). (3) checks every nonce bit is balanced,
    /// which fails if the permutation or the random bits were lost.
    #[test]
    fn restored_session_never_reissues_old_ids() {
        const N: usize = 50_000;
        let corr = SecretKey::generate().unwrap().correlation_id();
        let old = IdGenerator::new(corr.clone()).unwrap();
        let new = IdGenerator::new(corr).unwrap();

        let same = (0..1_000u64)
            .filter(|&b| old.permute(b << 32) == new.permute(b << 32))
            .count();
        assert_eq!(same, 0, "restored session reuses the permutation key");

        let earlier: HashSet<String> = (0..N).map(|_| old.next_id().unwrap().0).collect();
        assert_eq!(earlier.len(), N);
        let mut ones = [0u32; 65];
        for _ in 0..N {
            let id = new.next_id().unwrap();
            let v = nonce_value(&id);
            for (bit, count) in ones.iter_mut().enumerate() {
                *count += ((v >> bit) & 1) as u32;
            }
            assert!(
                !earlier.contains(id.as_str()),
                "restored client re-issued {id}"
            );
        }

        let sigma = (N as f64 * 0.25).sqrt();
        for (bit, &count) in ones.iter().enumerate() {
            let dev = (f64::from(count) - N as f64 / 2.0).abs();
            assert!(dev < 6.0 * sigma, "nonce bit {bit} biased: {count}/{N}");
        }
    }

    #[test]
    fn parse_from_host_userinfo_and_suffix_domains() {
        let id = generator().next_id().unwrap();
        let label = id.as_str();
        let d = "oast.test";
        let want = Some((id.clone(), None));
        assert_eq!(
            Payload::parse_from_host(&format!("user:pw@{label}.oast.test:80"), d),
            want
        );
        assert_eq!(
            Payload::parse_from_host(&format!("a@b@{label}.OAST.test.."), d),
            want
        );
        // A server domain that is a suffix of another domain.
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.evil-oast.test"), d),
            None
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.a.oast.test"), "a.oast.test"),
            want
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.a.oast.test"), d),
            None
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}..oast.test"), d),
            None
        );
        // IDN: matched in A-label form; Unicode is compared as-is, never panics.
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.xn--e1afmkfd.test"), "XN--e1afmkfd.test"),
            want
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.пример.test"), "xn--e1afmkfd.test"),
            None
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.ПРИМЕР.test"), "пример.test"),
            None
        );
    }

    #[test]
    fn parse_any_finds_payload_in_urls() {
        let id = generator().next_id().unwrap();
        let p = Payload::new(
            id.clone(),
            Some("ab"),
            Some(ServerLocation::new("10.0.0.1")),
        )
        .unwrap();
        let want = Some((id.clone(), Some("ab".to_owned())));
        for s in [
            format!("http://{p}"),
            format!("http://{p}/"),
            format!("http://{p}?q=1"),
            format!("https://{p}/x/y#f"),
            format!("\"{p}\""),
            format!("<img src=//{p}>"),
            format!("http://u@{}.oast.test:8080/", p.label()),
        ] {
            assert_eq!(Payload::parse_any(&s), want, "{s}");
        }
        assert_eq!(Payload::parse_any("http://10.0.0.1/"), None);
        assert_eq!(Payload::parse_any(""), None);
    }

    #[test]
    fn ids_have_layout() {
        let g = generator();
        let id = g.next_id().unwrap();
        assert_eq!(id.as_str().len(), ID_LEN);
        assert!(id.belongs_to(g.correlation()));
        assert_eq!(id.correlation(), g.correlation().as_str());
        assert_eq!(id.nonce().len(), NONCE_LEN);
        assert_eq!(PayloadId::parse(&id.as_str().to_uppercase()).unwrap(), id);
    }

    #[test]
    fn exhausted_counter_errors() {
        let g = generator();
        g.counter.store(u64::from(u32::MAX), Ordering::Relaxed);
        assert!(g.next_id().is_ok());
        assert!(matches!(g.next_id(), Err(OastError::IdSpaceExhausted)));
    }

    #[test]
    fn permutation_is_injective_on_sample() {
        let g = generator();
        let outs: HashSet<u64> = (0..10_000u64).map(|b| g.permute(b)).collect();
        assert_eq!(outs.len(), 10_000);
    }

    #[test]
    fn rejects_bad_ids() {
        assert!(PayloadId::parse("short").is_err());
        assert!(PayloadId::parse(&"a".repeat(34)).is_err());
        assert!(PayloadId::parse(&format!("{}-", "a".repeat(32))).is_err());
        assert!(serde_json::from_str::<PayloadId>("\"nope\"").is_err());
    }

    #[test]
    fn custom_data_validation() {
        assert_eq!(validate_custom_data(None), Ok(None));
        assert_eq!(validate_custom_data(Some("")), Ok(None));
        assert_eq!(
            validate_custom_data(Some("AbC123")),
            Ok(Some("abc123".into()))
        );
        assert_eq!(
            validate_custom_data(Some(&"x".repeat(16))),
            Ok(Some("x".repeat(16)))
        );
        assert_eq!(
            validate_custom_data(Some(&"x".repeat(17))),
            Err(CustomDataError::TooLong { len: 17 })
        );
        assert_eq!(
            validate_custom_data(Some("ab-c")),
            Err(CustomDataError::InvalidChar { index: 2, ch: '-' })
        );
        assert_eq!(
            validate_custom_data(Some("ab.c")),
            Err(CustomDataError::InvalidChar { index: 2, ch: '.' })
        );
        assert!(matches!(
            validate_custom_data(Some("é")),
            Err(CustomDataError::InvalidChar { index: 0, .. })
        ));
        assert!(validate_custom_data(Some("a b")).is_err());
    }

    #[test]
    fn display_forms() {
        let g = generator();
        let id = g.next_id().unwrap();
        let domain = Payload::new(
            id.clone(),
            Some("Tag1"),
            Some(ServerLocation::new("OAST.Example.com.")),
        )
        .unwrap();
        assert_eq!(domain.to_string(), format!("{id}tag1.oast.example.com"));
        let bare = Payload::new(id.clone(), None, None).unwrap();
        assert_eq!(bare.to_string(), id.as_str());
        let ip4 = Payload::new(id.clone(), None, Some(ServerLocation::new("10.0.0.1"))).unwrap();
        assert_eq!(ip4.to_string(), format!("10.0.0.1/{id}"));
        let ip6 = Payload::new(id.clone(), Some("x"), Some(ServerLocation::new("[::1]"))).unwrap();
        assert_eq!(ip6.to_string(), format!("[::1]/{id}x"));
        assert_eq!(
            Payload::parse_any(&ip6.to_string()),
            Some((id, Some("x".into())))
        );
    }

    #[test]
    fn subdomain_placement_display_parse_and_serde() {
        let g = generator();
        let id = g.next_id().unwrap();
        let domain = Some(ServerLocation::new("oast.example"));
        let p = Payload::new(id.clone(), Some("Tag1"), domain.clone())
            .unwrap()
            .with_placement(CustomDataPlacement::Subdomain);
        assert_eq!(p.placement(), CustomDataPlacement::Subdomain);
        assert_eq!(p.to_string(), format!("tag1.{id}.oast.example"));
        assert_eq!(p.label(), format!("tag1.{id}"));
        let parse = |h: &str| Payload::parse_from_host_subdomain(h, "oast.example");
        assert_eq!(
            parse(&p.to_string()),
            Some((id.clone(), Some("tag1".into())))
        );
        // Case folded, port and trailing dot tolerated; extra labels further
        // left are ignored.
        assert_eq!(
            parse(&format!(
                "www.TAG1.{}.OAST.example.:80",
                id.as_str().to_uppercase()
            )),
            Some((id.clone(), Some("tag1".into())))
        );
        // No custom label; one that is not valid custom data.
        assert_eq!(
            parse(&format!("{id}.oast.example")),
            Some((id.clone(), None))
        );
        assert_eq!(
            parse(&format!("{}.{id}.oast.example", "a".repeat(17))),
            Some((id.clone(), None))
        );
        // The one-label layout and foreign domains are not this layout.
        assert_eq!(parse(&format!("{id}tag1.oast.example")), None);
        assert_eq!(parse(&format!("tag1.{id}.other.example")), None);
        assert_eq!(
            Payload::parse_from_host_subdomain(&p.to_string(), "10.0.0.1"),
            None
        );
        // Without custom data the layouts coincide.
        let plain = Payload::new(id.clone(), None, domain)
            .unwrap()
            .with_placement(CustomDataPlacement::Subdomain);
        assert_eq!(plain.to_string(), format!("{id}.oast.example"));
        // Placement survives serde; old records default to suffix.
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Payload>(&json).unwrap(), p);
        let old = format!(r#"{{"id":"{id}","custom_data":"tag1","server":null}}"#);
        let old: Payload = serde_json::from_str(&old).unwrap();
        assert_eq!(old.placement(), CustomDataPlacement::Suffix);
        assert_eq!(old.to_string(), format!("{id}tag1"));
    }

    #[test]
    fn server_location_detects_literals() {
        assert!(ServerLocation::new("127.0.0.1").is_literal_ip);
        assert!(ServerLocation::new("::1").is_literal_ip);
        assert!(ServerLocation::new("[2001:db8::1]").is_literal_ip);
        let d = ServerLocation::new(" Oracle.Example. ");
        assert!(!d.is_literal_ip);
        assert_eq!(d.address, "oracle.example");
    }

    #[test]
    fn parse_from_host_edge_cases() {
        let id = generator().next_id().unwrap();
        let label = id.as_str();
        let d = "oast.test";
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.oast.test."), d),
            Some((id.clone(), None))
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.oast.test:8443"), d),
            Some((id.clone(), None))
        );
        // Wrong domain, a suffix-only match, and a non-payload label.
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.other.test"), d),
            None
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}xoast.test"), d),
            None
        );
        assert_eq!(Payload::parse_from_host("www.oast.test", d), None);
        assert_eq!(Payload::parse_from_host("oast.test", d), None);
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.1.2.3.4"), "1.2.3.4"),
            None
        );
        assert_eq!(Payload::parse_from_host("[::1]:80", d), None);
        // Payload one level deeper than the label next to the domain is not ours.
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.x.oast.test"), d),
            None
        );
        // Custom data too long / bad chars.
        assert_eq!(
            Payload::parse_from_host(&format!("{label}{}.oast.test", "a".repeat(17)), d),
            None
        );
        assert_eq!(
            Payload::parse_from_host(&format!("{label}_a.oast.test"), d),
            None
        );
        assert_eq!(Payload::parse_from_host("", d), None);
        assert_eq!(
            Payload::parse_from_host(&format!("{label}.oast.test"), ""),
            None
        );
    }

    #[test]
    fn payload_serde_validates() {
        let id = generator().next_id().unwrap();
        let p = Payload::new(id, Some("ab"), Some(ServerLocation::new("x.test"))).unwrap();
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Payload>(&json).unwrap(), p);
        let bad = json.replace("\"ab\"", "\"a.b\"");
        assert!(serde_json::from_str::<Payload>(&bad).is_err());
    }

    fn flip_case(s: &str, mask: &[bool]) -> String {
        s.chars()
            .zip(mask.iter().cycle())
            .map(|(c, up)| if *up { c.to_ascii_uppercase() } else { c })
            .collect()
    }

    proptest! {
        #[test]
        fn parsers_never_panic(s in "\\PC{0,120}", d in "\\PC{0,40}") {
            let _ = PayloadId::parse(&s);
            let _ = Payload::parse_label(&s);
            let _ = Payload::parse_any(&s);
            let _ = Payload::parse_from_host(&s, &d);
            let _ = validate_custom_data(Some(&s));
            let _ = ServerLocation::new(&s).to_string();
        }

        #[test]
        fn parsers_never_panic_on_near_misses(
            s in "[a-zA-Z0-9.:@/_\\[\\]-]{0,100}",
            d in "[a-zA-Z0-9.:\\[\\]-]{0,30}",
        ) {
            let _ = Payload::parse_from_host(&s, &d);
            let _ = Payload::parse_any(&s);
            if let Some((id, custom)) = Payload::parse_label(&s) {
                prop_assert_eq!(id.as_str().len(), ID_LEN);
                prop_assert!(custom.map_or(0, |c| c.len()) <= MAX_CUSTOM_DATA_LEN);
            }
        }

        #[test]
        fn ids_are_dns_labels(_seed in 0u8..=255) {
            let g = generator();
            for _ in 0..16 {
                let p = Payload::new(g.next_id().unwrap(), Some(&"Z9".repeat(8)), None).unwrap();
                let label = p.label();
                prop_assert!(!label.is_empty() && label.len() <= MAX_LABEL_LEN);
                prop_assert!(label.bytes().all(is_label_char));
                prop_assert!(!label.starts_with('-') && !label.ends_with('-'));
            }
        }

        #[test]
        fn display_parse_round_trip(
            custom in proptest::option::of("[A-Za-z0-9]{0,16}"),
            prefixes in proptest::collection::vec("[a-z0-9]{1,10}", 0..3),
            domain in "[a-z][a-z0-9]{0,10}(\\.[a-z][a-z0-9]{0,10}){0,3}",
            with_server in any::<bool>(),
            case_mask in proptest::collection::vec(any::<bool>(), 2..8),
            trailing_dot in any::<bool>(),
        ) {
            let id = generator().next_id().unwrap();
            let server = with_server.then(|| ServerLocation::new(&domain));
            let p = Payload::new(id.clone(), custom.as_deref(), server).unwrap();
            let expected_custom = custom
                .filter(|c| !c.is_empty())
                .map(|c| c.to_ascii_lowercase());
            prop_assert_eq!(p.custom_data(), expected_custom.as_deref());
            let shown = p.to_string();
            let expected = Some((id.clone(), expected_custom.clone()));

            prop_assert_eq!(&Payload::parse_any(&flip_case(&shown, &case_mask)), &expected);
            prop_assert_eq!(&Payload::parse_label(&flip_case(&p.label(), &case_mask)), &expected);

            let host = if with_server {
                shown.clone()
            } else {
                format!("{shown}.{domain}")
            };
            let mut host = prefixes.iter().fold(host, |h, pre| format!("{pre}.{h}"));
            if trailing_dot {
                host.push('.');
            }
            let host = flip_case(&host, &case_mask);
            let domain_cased = flip_case(&domain, &case_mask[1..]);
            prop_assert_eq!(Payload::parse_from_host(&host, &domain_cased), expected);
        }
    }
}
