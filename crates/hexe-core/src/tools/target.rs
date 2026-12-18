//! What a tool is pointed at, plus the host(s) a scope policy must vet.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::error::ToolError;

/// A validated tool target: the raw value plus the hosts it resolves to.
///
/// The raw value is what adapters put on the command line (a host, a CIDR, a
/// domain or a URL). `hosts` is what [`TargetPolicy`](super::TargetPolicy)
/// checks: for URLs it is the authority's host, otherwise the value minus any
/// `:port` suffix; lower-cased, trailing dot removed, IP addresses in
/// canonical form. CIDR blocks keep their `/prefix` and policies must treat
/// them as ranges. Anything ambiguous is refused (see `host_of`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolTarget {
    values: Vec<String>,
    hosts: Vec<String>,
}

impl ToolTarget {
    /// Parses one target (host, IP, CIDR, domain or URL).
    pub fn parse(value: &str) -> Result<Self, ToolError> {
        Self::many([value])
    }

    /// Parses several targets; fails on the first invalid one or if none given.
    pub fn many<I, S>(values: I) -> Result<Self, ToolError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut out = Self {
            values: Vec::new(),
            hosts: Vec::new(),
        };
        for value in values {
            let value = validate(value.as_ref())?;
            let host = host_of(&value).map_err(|reason| ToolError::InvalidTarget {
                target: value.clone(),
                reason,
            })?;
            if !out.hosts.contains(&host) {
                out.hosts.push(host);
            }
            out.values.push(value);
        }
        if out.values.is_empty() {
            return Err(ToolError::InvalidTarget {
                target: String::new(),
                reason: "no target given",
            });
        }
        Ok(out)
    }

    /// The first (primary) target value as given (trimmed).
    pub fn value(&self) -> &str {
        // Invariant: `many` refuses to build an empty target list.
        self.values.first().map(String::as_str).unwrap_or_default()
    }

    /// All target values, in order.
    pub fn values(&self) -> &[String] {
        &self.values
    }

    /// Distinct hosts the targets point at, for scope checks.
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// The `:port` each target value names (`10.0.0.5:8443`,
    /// `[::1]:443`, `https://h:8443/`), in value order; `None` for a value
    /// without one (an empty `:` included). Digits only, not range-checked.
    pub fn ports(&self) -> Vec<Option<&str>> {
        self.values.iter().map(|v| port_of(v)).collect()
    }
}

/// The explicit port of a validated target value (see [`ToolTarget::ports`]).
fn port_of(value: &str) -> Option<&str> {
    let authority = match value.find("://") {
        Some(i) => {
            let rest = value.get(i + 3..)?;
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let auth = rest.get(..end)?;
            auth.rsplit_once('@').map_or(auth, |(_, h)| h)
        }
        // A CIDR block names no port.
        None if value.contains('/') => return None,
        None => value,
    };
    let port = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split_once(']')?.1.strip_prefix(':')?
    } else if authority.parse::<Ipv6Addr>().is_ok() {
        return None;
    } else {
        authority.rsplit_once(':')?.1
    };
    (!port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())).then_some(port)
}

/// What a CIDR target covers (CQ-2): how many addresses, and the block the
/// prefix really names when the typed address has bits set beyond it
/// (`127.0.0.1/0` is `0.0.0.0/0`). Read from a vetted host
/// ([`ToolTarget::hosts`]); it changes nothing about scope checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CidrBlock {
    /// The block as vetted (`127.0.0.1/0`).
    pub given: String,
    /// The block the prefix names, when it differs from [`Self::given`]
    /// (host bits set). `None` for a network address and for a name, whose
    /// address is not known here.
    pub network: Option<String>,
    /// Address bits the prefix leaves free: the block holds
    /// `2^host_bits` addresses.
    pub host_bits: u8,
    /// An IPv6 block.
    pub v6: bool,
}

impl CidrBlock {
    /// A block with more free bits than this (more than 65,536 addresses,
    /// IPv4 or IPv6 alike) is wide: the review calls it out and Cancel is
    /// its default.
    pub const WIDE_BITS: u8 = 16;

    /// Reads a vetted `addr/prefix` host; `None` for anything else.
    pub fn parse(host: &str) -> Option<Self> {
        let (addr, prefix) = host.split_once('/')?;
        let prefix: u8 = prefix.parse().ok()?;
        if let Ok(ip) = addr.parse::<Ipv4Addr>() {
            let host_bits = 32u8.checked_sub(prefix)?;
            // A shift by the whole width (`/0`) is no mask at all.
            let mask = u32::MAX.checked_shl(u32::from(host_bits)).unwrap_or(0);
            let net = Ipv4Addr::from(u32::from(ip) & mask);
            return Some(Self {
                given: host.to_owned(),
                network: (net != ip).then(|| format!("{net}/{prefix}")),
                host_bits,
                v6: false,
            });
        }
        if let Ok(ip) = addr.parse::<Ipv6Addr>() {
            let host_bits = 128u8.checked_sub(prefix)?;
            let mask = u128::MAX.checked_shl(u32::from(host_bits)).unwrap_or(0);
            let net = Ipv6Addr::from(u128::from(ip) & mask);
            return Some(Self {
                given: host.to_owned(),
                network: (net != ip).then(|| format!("{net}/{prefix}")),
                host_bits,
                v6: true,
            });
        }
        // A name: the tool resolves it. A prefix an IPv4 address can have
        // is read as IPv4 (what nmap does by default), a longer one as IPv6.
        let v6 = prefix > 32;
        let width: u8 = if v6 { 128 } else { 32 };
        Some(Self {
            given: host.to_owned(),
            network: None,
            host_bits: width.checked_sub(prefix)?,
            v6,
        })
    }

    /// How many addresses the block holds; `None` when that does not fit
    /// (`::/0`, 2^128).
    pub fn addresses(&self) -> Option<u128> {
        1u128.checked_shl(u32::from(self.host_bits))
    }

    /// True for more than 65,536 addresses ([`Self::WIDE_BITS`]).
    pub fn is_wide(&self) -> bool {
        self.host_bits > Self::WIDE_BITS
    }

    /// The block the prefix names: [`Self::network`], else as given.
    pub fn effective(&self) -> &str {
        self.network.as_deref().unwrap_or(&self.given)
    }

    /// `256 addresses`, `4 294 967 296 addresses (every IPv4 address)`,
    /// `2^96 addresses`: exact up to 2^64, a power of two above.
    pub fn count_label(&self) -> String {
        let all = match (self.v6, self.host_bits) {
            (false, 32) => " (every IPv4 address)",
            (true, 128) => " (every IPv6 address)",
            _ => "",
        };
        match self.addresses() {
            Some(1) => "1 address".to_owned(),
            Some(n) if self.host_bits <= 64 => format!("{} addresses{all}", grouped(n)),
            _ => format!("2^{} addresses{all}", self.host_bits),
        }
    }
}

/// `4294967296` as `4 294 967 296`, grouped as the scan confirm's size
/// line is ([`crate::actions::grouped`], QA-312).
fn grouped(n: u128) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

fn validate(raw: &str) -> Result<String, ToolError> {
    let value = raw.trim();
    let reject = |reason| {
        Err(ToolError::InvalidTarget {
            target: raw.to_owned(),
            reason,
        })
    };
    if value.is_empty() {
        return reject("target is empty");
    }
    if value.starts_with('-') {
        // Would be read as an option by the tool: argument injection.
        return reject("target must not start with '-'");
    }
    if value.chars().any(char::is_control) {
        return reject("target contains control characters");
    }
    Ok(value.to_owned())
}

/// Extracts and validates the host part of a target for scope checks.
///
/// The result is what adapters such as nmap put on the command line and what
/// the policy vets, so it must be a single, unambiguous host: lower-case,
/// no trailing dot, never option-like, and free of anything (`,`, `%`, `@`,
/// `\`, whitespace, nmap octet ranges, inet_aton short forms) that a tool or
/// resolver could expand into a different or additional host.
fn host_of(value: &str) -> Result<String, &'static str> {
    let (authority, is_url) = match value.find("://") {
        Some(i) => {
            let rest = value.get(i + 3..).unwrap_or_default();
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let auth = rest.get(..end).unwrap_or(rest);
            if auth.contains('\\') || auth.contains(char::is_whitespace) {
                // WHATWG parsers read `\` as `/`, Go's net/url rejects it:
                // the host would depend on which parser the tool uses.
                return Err("URL authority contains '\\' or whitespace");
            }
            (auth.rsplit_once('@').map_or(auth, |(_, h)| h), true)
        }
        None => (value, false),
    };
    if let Some(stripped) = authority.strip_prefix('[') {
        let (inner, after) = stripped
            .split_once(']')
            .ok_or("unterminated '[' in IPv6 host")?;
        if !after.is_empty() && !is_port_suffix(after) {
            return Err("unexpected characters after ']'");
        }
        return inner
            .parse::<Ipv6Addr>()
            .map(|ip| ip.to_string())
            .map_err(|_| "bracketed host is not an IPv6 address");
    }
    if let Ok(ip) = authority.parse::<Ipv6Addr>() {
        if is_url {
            return Err("IPv6 hosts in URLs must be bracketed");
        }
        return Ok(ip.to_string());
    }
    if !is_url {
        if let Some((addr, prefix)) = authority.split_once('/') {
            // CIDR block: the policy receives `addr/prefix` and must treat
            // it as a range. Normalise the address first so the prefix is
            // checked against the right address family (QA-372).
            let addr = match addr.parse::<Ipv6Addr>() {
                Ok(ip) => ip.to_string(),
                Err(_) => host_name(addr)?,
            };
            // QA-314/QA-372: an IPv4 block has at most 32 prefix bits, an
            // IPv6 one at most 128; nmap refuses more. Give the family's
            // own reason rather than a misleading "not numeric".
            let is_v4 = addr.parse::<Ipv4Addr>().is_ok();
            if prefix.is_empty() {
                return Err("a CIDR prefix is required after '/'");
            }
            if prefix.starts_with('-') {
                return Err("a CIDR prefix must not be negative");
            }
            if !prefix.bytes().all(|b| b.is_ascii_digit()) {
                return Err("only a numeric CIDR prefix may follow '/'");
            }
            let too_wide = match prefix.parse::<u8>() {
                Ok(p) => p > if is_v4 { 32 } else { 128 },
                // More digits than any prefix can hold.
                Err(_) => true,
            };
            if too_wide {
                return Err(if is_v4 {
                    "an IPv4 CIDR prefix is at most 32"
                } else {
                    "an IPv6 CIDR prefix is at most 128"
                });
            }
            return Ok(format!("{addr}/{prefix}"));
        }
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if is_port_suffix(&format!(":{port}")) => h,
        Some(_) => return Err("invalid port"),
        None => authority,
    };
    host_name(host)
}

/// `:` followed by an optional run of digits (URLs allow an empty port).
fn is_port_suffix(s: &str) -> bool {
    s.strip_prefix(':')
        .is_some_and(|p| p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Validates and normalizes a DNS name or IPv4 address.
fn host_name(host: &str) -> Result<String, &'static str> {
    let host = host.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    if host.is_empty() {
        return Err("host is empty");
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
    let last = host.rsplit('.').next().unwrap_or(host);
    let numeric_last = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
    let hex_last = last.starts_with("0x");
    if numeric_last
        || hex_last
        || host
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        // Not a DNS name, so it must be a canonical dotted quad: rejects nmap
        // ranges (`10.0.0.1-9`) and resolver short forms (`127.1`, `0x7f.1`).
        return host
            .parse::<Ipv4Addr>()
            .map(|ip| ip.to_string())
            .map_err(|_| "numeric host must be a dotted-quad IPv4 address (use CIDR for ranges)");
    }
    Ok(host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(v: &str) -> Vec<String> {
        ToolTarget::parse(v)
            .map(|t| t.hosts().to_vec())
            .unwrap_or_default()
    }

    /// Reason behind a refused target, or `None` if it parsed.
    fn reason(v: &str) -> Option<&'static str> {
        match ToolTarget::parse(v) {
            Err(ToolError::InvalidTarget { reason, .. }) => Some(reason),
            _ => None,
        }
    }

    /// QA-314: `/33` on an IPv4 address is refused; IPv6 keeps 128.
    #[test]
    fn cidr_prefixes_fit_the_address_family() {
        assert!(ToolTarget::parse("10.0.0.1/33").is_err());
        assert!(ToolTarget::parse("10.0.0.0/32").is_ok());
        assert!(ToolTarget::parse("2001:db8::/129").is_err());
        assert_eq!(hosts("2001:db8::/128"), ["2001:db8::/128"]);
    }

    /// QA-372: each refused prefix names the real reason, not a misleading
    /// "not numeric".
    #[test]
    fn cidr_prefix_reasons_are_family_specific() {
        assert_eq!(
            reason("10.0.0.0/33"),
            Some("an IPv4 CIDR prefix is at most 32")
        );
        assert_eq!(
            reason("::1/129"),
            Some("an IPv6 CIDR prefix is at most 128")
        );
        assert_eq!(
            reason("2001:db8::/300"),
            Some("an IPv6 CIDR prefix is at most 128")
        );
        assert_eq!(
            reason("10.0.0.0/-1"),
            Some("a CIDR prefix must not be negative")
        );
        assert_eq!(reason("::1/-1"), Some("a CIDR prefix must not be negative"));
        assert_eq!(
            reason("10.0.0.0/"),
            Some("a CIDR prefix is required after '/'")
        );
        assert_eq!(
            reason("10.0.0.0/ab"),
            Some("only a numeric CIDR prefix may follow '/'")
        );
    }

    /// CQ-2: `127.0.0.1/0` was reviewed like one host. A block says how
    /// many addresses it covers, names the block its prefix really means,
    /// and is wide above 65,536 addresses in either family.
    #[test]
    fn cidr_blocks_count_normalise_and_flag_wide_ranges() {
        let block = |v: &str| {
            let hosts = hosts(v);
            assert_eq!(hosts.len(), 1, "{v}");
            CidrBlock::parse(&hosts[0])
        };
        let all = block("127.0.0.1/0").unwrap();
        assert_eq!(all.network.as_deref(), Some("0.0.0.0/0"));
        assert_eq!(all.effective(), "0.0.0.0/0");
        assert_eq!(
            all.count_label(),
            "4 294 967 296 addresses (every IPv4 address)"
        );
        assert!(all.is_wide());
        let lan = block("10.0.0.0/24").unwrap();
        assert_eq!(lan.network, None);
        assert_eq!(lan.count_label(), "256 addresses");
        assert!(!lan.is_wide());
        let bits = block("10.1.2.3/24").unwrap();
        assert_eq!(bits.network.as_deref(), Some("10.1.2.0/24"));
        // The threshold: /16 is 65,536 (not wide), /15 is more.
        assert!(!block("10.0.0.0/16").unwrap().is_wide());
        assert!(block("10.0.0.0/15").unwrap().is_wide());
        assert_eq!(block("10.0.0.7/32").unwrap().count_label(), "1 address");
        assert_eq!(block("10.0.0.7/32").unwrap().network, None);
        // IPv6: the same count decides, and nothing overflows at `/0`.
        assert!(!block("2001:db8::/112").unwrap().is_wide());
        assert!(block("2001:db8::/111").unwrap().is_wide());
        let v6 = block("2001:db8::1/64").unwrap();
        assert_eq!(v6.network.as_deref(), Some("2001:db8::/64"));
        assert_eq!(v6.count_label(), "18 446 744 073 709 551 616 addresses");
        let v6_all = block("::1/0").unwrap();
        assert_eq!(v6_all.network.as_deref(), Some("::/0"));
        assert_eq!(v6_all.addresses(), None);
        assert_eq!(v6_all.count_label(), "2^128 addresses (every IPv6 address)");
        assert_eq!(
            block("2001:db8::/32").unwrap().count_label(),
            "2^96 addresses"
        );
        // A name: counted, never normalised (its address is not known).
        let name = block("scanme.example/8").unwrap();
        assert_eq!(name.network, None);
        assert_eq!(name.count_label(), "16 777 216 addresses");
        assert!(name.is_wide());
        // Not a block.
        assert_eq!(CidrBlock::parse("10.0.0.1"), None);
        assert_eq!(CidrBlock::parse("a.example"), None);
        assert_eq!(CidrBlock::parse("10.0.0.0/33"), None);
    }

    #[test]
    fn extracts_hosts() {
        assert_eq!(hosts("Example.COM"), ["example.com"]);
        assert_eq!(hosts("example.com:8443"), ["example.com"]);
        assert_eq!(
            hosts("https://user:pw@a.example:8080/FUZZ?x=1"),
            ["a.example"]
        );
        assert_eq!(hosts("http://[::1]:8080/"), ["::1"]);
        assert_eq!(hosts("::1"), ["::1"]);
        assert_eq!(hosts("10.0.0.0/24"), ["10.0.0.0/24"]);
        assert_eq!(hosts("  spaced.example  "), ["spaced.example"]);
    }

    #[test]
    fn rejects_bad_targets() {
        for bad in ["", "   ", "-oN/tmp/x", "a\nb", "a\0b"] {
            assert!(
                matches!(ToolTarget::parse(bad), Err(ToolError::InvalidTarget { .. })),
                "{bad:?} accepted"
            );
        }
        assert!(ToolTarget::many(Vec::<String>::new()).is_err());
    }

    #[test]
    fn many_dedups_hosts_but_keeps_values() {
        let t = ToolTarget::many(["a.example", "http://a.example/x", "b.example"]);
        let t = t.ok();
        assert_eq!(t.as_ref().map(|t| t.values().len()), Some(3));
        assert_eq!(
            t.as_ref().map(|t| t.hosts().to_vec()),
            Some(vec!["a.example".to_owned(), "b.example".to_owned()])
        );
    }
}
