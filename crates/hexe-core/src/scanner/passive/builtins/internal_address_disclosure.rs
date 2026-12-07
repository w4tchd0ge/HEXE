//! `internal-address-disclosure` (plan §5; info · firm; key host + address):
//! a private, loopback or link-local IPv4/IPv6 address, or an internal host
//! name (`*.internal`, `*.local`, `*.corp`, `*.lan`, `*.intranet`), in a
//! response header or body. The target's own address (a lab target reached
//! by its private IP) and version strings (`?v=10.0.0.1`) are not reported.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;

use regex::bytes::Regex;

use crate::findings::Severity;
use crate::http::{HttpMessage, Span};
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "internal-address-disclosure",
        "Internal address disclosed",
        judge,
    )
}

struct Patterns {
    v4: Regex,
    v6: Regex,
    name: Regex,
}

fn patterns() -> Option<&'static Patterns> {
    static RE: OnceLock<Option<Patterns>> = OnceLock::new();
    RE.get_or_init(|| {
        Some(Patterns {
            v4: Regex::new(r"[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}").ok()?,
            v6: Regex::new(r"(?i)\b(?:fe[89ab][0-9a-f]|f[cd][0-9a-f]{2}):[0-9a-f:]*[0-9a-f]")
                .ok()?,
            name: Regex::new(
                r"(?i)\b[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?)*\.(?:internal|local|corp|lan|intranet)\b",
            )
            .ok()?,
        })
    })
    .as_ref()
}

/// True for an address no outsider should learn.
fn private_v4(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback() || ip.is_link_local()
}

fn private_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    (first & 0xffc0) == 0xfe80 || (first & 0xfe00) == 0xfc00
}

/// True when the bytes before `at` make the match a version, not an address.
fn version_context(hay: &[u8], at: usize) -> bool {
    let before = &hay[at.saturating_sub(10)..at];
    let lower = before.to_ascii_lowercase();
    lower.ends_with(b"v=")
        || lower.ends_with(b"ver=")
        || lower.ends_with(b"version=")
        || lower.ends_with(b"v")
        || lower.ends_with(b"version ")
}

/// The internal addresses in `hay` (at `base`): (text, span).
fn scan(hay: &[u8], base: usize, own: &str) -> Vec<(String, Span)> {
    let Some(p) = patterns() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in p.v4.find_iter(hay) {
        let (s, e) = (m.start(), m.end());
        // Part of a longer dotted number.
        let prev = s.checked_sub(1).and_then(|i| hay.get(i));
        if prev.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'.')
            || hay.get(e).is_some_and(|b| b.is_ascii_digit())
            || (hay.get(e) == Some(&b'.') && hay.get(e + 1).is_some_and(u8::is_ascii_digit))
        {
            continue;
        }
        let text = String::from_utf8_lossy(m.as_bytes()).into_owned();
        let Ok(ip) = text.parse::<Ipv4Addr>() else {
            continue;
        };
        if !private_v4(ip) || text == own || version_context(hay, s) {
            continue;
        }
        out.push((text, Span::new(base + s, base + e)));
    }
    for m in p.v6.find_iter(hay) {
        let text = String::from_utf8_lossy(m.as_bytes()).into_owned();
        let Ok(ip) = text.parse::<Ipv6Addr>() else {
            continue;
        };
        if !private_v6(ip) || text.eq_ignore_ascii_case(own.trim_matches(['[', ']'])) {
            continue;
        }
        out.push((text, Span::new(base + m.start(), base + m.end())));
    }
    for m in p.name.find_iter(hay) {
        let e = m.end();
        // `x.internal.example.com` is a public name.
        if hay.get(e) == Some(&b'.') && hay.get(e + 1).is_some_and(u8::is_ascii_alphanumeric) {
            continue;
        }
        if hay.get(e).is_some_and(|b| *b == b'-' || *b == b'@') {
            continue;
        }
        let text = String::from_utf8_lossy(m.as_bytes()).to_ascii_lowercase();
        if text == own {
            continue;
        }
        out.push((text, Span::new(base + m.start(), base + e)));
    }
    out
}

/// The addresses in `resp`'s header values and (capped) body.
fn found(resp: &HttpMessage, own: &str) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    for h in resp.headers() {
        let value = resp.span_bytes(h.value);
        out.extend(scan(value, h.value.start, own));
    }
    let (body, base) = util::body(resp);
    out.extend(scan(body, base, own));
    out
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let own = input.target.host.to_ascii_lowercase();
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (addr, span) in found(resp, &own) {
        if seen.contains(&addr) || seen.len() >= 16 {
            continue;
        }
        seen.push(addr.clone());
        out.push(
            PassiveHit::new(
                format!("Internal address disclosed: {addr}"),
                Severity::Info,
                0.75,
            )
            .detail(
                "A response names an address or host that only exists inside the target's network.",
            )
            .span(FindingSide::Response, span)
            .item(addr),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addrs(s: &str) -> Vec<String> {
        scan(s.as_bytes(), 0, "10.0.0.5")
            .into_iter()
            .map(|(a, _)| a)
            .collect()
    }

    #[test]
    fn private_public_and_versions() {
        assert_eq!(addrs("up 10.20.30.40:8080"), ["10.20.30.40"]);
        assert!(addrs("up 203.0.113.40").is_empty());
        assert!(addrs("app.js?v=10.0.0.1").is_empty());
        assert!(addrs("served by 10.0.0.5").is_empty());
        assert!(addrs("1.10.0.0.1.2").is_empty());
        assert_eq!(
            addrs("fe80::1ff:fe23:4567:890a"),
            ["fe80::1ff:fe23:4567:890a"]
        );
        assert_eq!(addrs("db orders-db.internal down"), ["orders-db.internal"]);
        assert!(addrs("see a.internal.example.com").is_empty());
    }
}
