//! Host normalisation and validation for leaf certificate subjects.
//!
//! The proxy learns the host it must impersonate from a `CONNECT` line or a
//! TLS SNI value, both of which are attacker-influenced. Everything here is
//! therefore strict: we accept DNS names made of LDH (plus `_`) labels and IP
//! literals (with or without IPv6 brackets) and reject anything else with a
//! typed [`HostError`].

use std::fmt;
use std::net::{IpAddr, Ipv6Addr};

/// Maximum length of a DNS name in presentation form (no trailing dot).
pub const MAX_HOST_LEN: usize = 253;

/// Maximum length of a single DNS label.
const MAX_LABEL_LEN: usize = 63;

/// Why a host string was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    /// The host was empty (or only a trailing dot).
    #[error("host is empty")]
    Empty,
    /// The host exceeds the 253-byte DNS name limit.
    #[error("host is {0} bytes long; the limit is {MAX_HOST_LEN}")]
    TooLong(usize),
    /// The host contains non-ASCII characters (IDNs must be punycoded first).
    #[error("host contains non-ASCII characters; use the punycode (xn--) form")]
    NonAscii,
    /// A label is empty, too long, or contains forbidden characters.
    #[error("invalid DNS label {0:?}")]
    InvalidLabel(String),
    /// A bracketed literal did not contain a valid IPv6 address.
    #[error("invalid IPv6 literal {0:?}")]
    InvalidIpv6(String),
}

/// A normalised leaf-certificate subject: either a DNS name or an IP address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LeafHost {
    /// Lowercased DNS name without a trailing dot.
    Dns(String),
    /// IPv4 or IPv6 address.
    Ip(IpAddr),
}

impl LeafHost {
    /// Parse and normalise `host` (lowercase, trailing dot stripped, IPv6
    /// brackets removed).
    pub fn parse(host: &str) -> Result<Self, HostError> {
        if host.is_empty() {
            return Err(HostError::Empty);
        }
        // Cheap bound before any allocation; the bracketed IPv6 form and a
        // trailing dot add at most two bytes over the real limit.
        if host.len() > MAX_HOST_LEN + 2 {
            return Err(HostError::TooLong(host.len()));
        }
        if !host.is_ascii() {
            return Err(HostError::NonAscii);
        }

        if let Some(inner) = host.strip_prefix('[') {
            let inner = inner
                .strip_suffix(']')
                .ok_or_else(|| HostError::InvalidIpv6(host.to_owned()))?;
            return inner
                .parse::<Ipv6Addr>()
                .map(|ip| LeafHost::Ip(IpAddr::V6(ip)))
                .map_err(|_| HostError::InvalidIpv6(host.to_owned()));
        }
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(LeafHost::Ip(ip));
        }

        let name = host.strip_suffix('.').unwrap_or(host);
        if name.is_empty() {
            return Err(HostError::Empty);
        }
        if name.len() > MAX_HOST_LEN {
            return Err(HostError::TooLong(name.len()));
        }
        let name = name.to_ascii_lowercase();
        for label in name.split('.') {
            validate_label(label)?;
        }
        // A name whose last label is all digits is a malformed IPv4 literal
        // (e.g. `1.2.3.256`), not a DNS name; TLDs are never all-numeric.
        if name
            .rsplit('.')
            .next()
            .is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(HostError::InvalidLabel(name));
        }
        Ok(LeafHost::Dns(name))
    }

    /// True if this is an IP-address host.
    pub fn is_ip(&self) -> bool {
        matches!(self, LeafHost::Ip(_))
    }
}

impl fmt::Display for LeafHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LeafHost::Dns(name) => f.write_str(name),
            LeafHost::Ip(ip) => write!(f, "{ip}"),
        }
    }
}

/// Check one already-lowercased label: 1–63 bytes of `[a-z0-9_-]`, not
/// starting or ending with `-`. Underscores are tolerated because they occur
/// in real hostnames and browsers accept them in SANs.
fn validate_label(label: &str) -> Result<(), HostError> {
    let ok = !label.is_empty()
        && label.len() <= MAX_LABEL_LEN
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(HostError::InvalidLabel(label.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn dns_names_are_normalised() {
        assert_eq!(
            LeafHost::parse("Example.COM.").unwrap(),
            LeafHost::Dns("example.com".into())
        );
        assert_eq!(
            LeafHost::parse("a-b_c.example").unwrap(),
            LeafHost::Dns("a-b_c.example".into())
        );
        assert_eq!(
            LeafHost::parse("localhost").unwrap(),
            LeafHost::Dns("localhost".into())
        );
    }

    #[test]
    fn ip_literals() {
        assert_eq!(
            LeafHost::parse("127.0.0.1").unwrap(),
            LeafHost::Ip(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        assert_eq!(
            LeafHost::parse("::1").unwrap(),
            LeafHost::Ip(IpAddr::V6(Ipv6Addr::LOCALHOST))
        );
        assert_eq!(
            LeafHost::parse("[::1]").unwrap(),
            LeafHost::Ip(IpAddr::V6(Ipv6Addr::LOCALHOST))
        );
        assert_eq!(
            LeafHost::parse("[2001:DB8::1]").unwrap().to_string(),
            "2001:db8::1"
        );
        assert!(LeafHost::parse("::1").unwrap().is_ip());
    }

    #[test]
    fn rejects_bad_hosts() {
        assert_eq!(LeafHost::parse(""), Err(HostError::Empty));
        assert_eq!(LeafHost::parse("."), Err(HostError::Empty));
        assert!(matches!(
            LeafHost::parse(&"a".repeat(300)),
            Err(HostError::TooLong(300))
        ));
        let long = vec!["a".repeat(63); 4].join("."); // 255 bytes
        assert!(matches!(
            LeafHost::parse(&long),
            Err(HostError::TooLong(255))
        ));
        assert!(matches!(
            LeafHost::parse(&"a".repeat(64)),
            Err(HostError::InvalidLabel(_))
        ));
        for bad in [
            "a..b",
            "-a.com",
            "a-.com",
            "a b.com",
            "host:443",
            "*.example.com",
            "a/b",
            "1.2.3.256",
            "fe80::1%eth0",
            "..",
        ] {
            assert!(
                matches!(LeafHost::parse(bad), Err(HostError::InvalidLabel(_))),
                "{bad:?} should be an invalid label, got {:?}",
                LeafHost::parse(bad)
            );
        }
        assert_eq!(LeafHost::parse("bücher.de"), Err(HostError::NonAscii));
        assert!(matches!(
            LeafHost::parse("[::1"),
            Err(HostError::InvalidIpv6(_))
        ));
        assert!(matches!(
            LeafHost::parse("[127.0.0.1]"),
            Err(HostError::InvalidIpv6(_))
        ));
        assert!(matches!(
            LeafHost::parse("[nope]"),
            Err(HostError::InvalidIpv6(_))
        ));
    }

    #[test]
    fn max_length_name_is_accepted() {
        // 63+1+63+1+63+1+61 = 253
        let name = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61)
        );
        assert_eq!(name.len(), 253);
        assert!(LeafHost::parse(&name).is_ok());
        assert!(LeafHost::parse(&format!("{name}.")).is_ok());
    }

    proptest! {
        /// The host comes from a CONNECT line or an SNI value.
        #[test]
        fn hostile_hosts_never_panic_and_normalise_once(
            host in prop_oneof![any::<String>(), "[\\[\\]:a-fA-F0-9._-]{0,40}"],
        ) {
            if let Ok(h) = LeafHost::parse(&host) {
                prop_assert_eq!(LeafHost::parse(&h.to_string()), Ok(h));
            }
        }
    }
}
