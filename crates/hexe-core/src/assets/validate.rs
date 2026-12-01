//! Strict validation of untrusted scan values (IPs, hostnames, ports)
//! before they are trusted as identifiers or template values.
//!
//! A PTR record, an NSE banner or a crafted XML file can carry anything:
//! `-oX /tmp/x`, `;rm -rf ~`, terminal escapes. These checks are the gate
//! the action registry (S3) puts in front of every argv template value, and
//! the import uses them to set [`Hostname::validated`](super::Hostname).
//! Every accepted value comes back in **canonical form**; callers must use
//! the returned value, never the input text. The rules:
//!
//! **IP addresses** ([`ip`]) as `std::net` parses them, then canonicalised:
//!
//! - IPv4 is dotted-quad only: no leading zeros (`010.0.0.1`, which
//!   `inet_aton` reads as octal), no hex (`0x7f.0.0.1`), no shortened
//!   forms (`127.1`), no sign, no surrounding whitespace;
//! - IPv6 has no brackets (`[::1]`) and no zone id (`fe80::1%eth0`: the
//!   zone is an interface name, i.e. attacker text); it is returned in
//!   RFC 5952 form;
//! - an IPv4-mapped IPv6 address (`::ffff:192.0.2.1`) is returned as the
//!   IPv4 address it maps to, so it merges with (and is scope-checked as)
//!   that host. Other IPv6 forms with an embedded IPv4 are kept as IPv6.
//!
//! No IP text can start with `-` or hold whitespace; an IPv6 address does
//! contain `:`, so templates that put `{ip}` after a `host:port` style
//! separator must bracket it themselves (S3).
//!
//! **Hostnames** ([`hostname`]) in strict LDH form, returned lower-cased:
//!
//! - ASCII letters, digits, `-` and `.` only: no whitespace, control
//!   characters, NUL, `_`, `/`, `\`, `:`, `%` or shell metacharacters;
//! - labels of 1–63 bytes; **no label starts or ends with `-`** (so no
//!   label, in particular the first, reads as an option);
//! - at most 253 bytes; one trailing root dot (`example.com.`) is dropped,
//!   two (`a..`) or a lone `.` are an empty label;
//! - IDN must arrive as `xn--` punycode, which is accepted as LDH and
//!   never decoded (so it is displayed as ASCII, no homographs); raw
//!   non-ASCII (`bücher.example`) is refused;
//! - the final label must not look like a number to an IPv4 parser:
//!   neither all digits (`1.2.3.4`, `1.2.3.4.5`, `example.123`) nor hex
//!   (`127.0.0.0x1`, `0x7f`), which `inet_aton` and the WHATWG URL parser
//!   would read as an IPv4 address.
//!
//! **Ports**: [`port`] takes `1..=65535`; [`port_str`] takes exactly the
//! canonical decimal text: digits only, no sign (`+80`), no whitespace
//! (` 80`), no leading zero (`080`, which an octal-minded parser reads
//! differently), no `0`.
//!
//! Text that fails these checks is still stored (as untrusted, see
//! [`Hostname::validated`](super::Hostname)); [`preview`] is the only way
//! it should reach a message or log line.

use std::fmt;
use std::net::IpAddr;

use crate::net::{Scheme, Target};

/// Longest hostname (RFC 1035, without the root dot).
pub const MAX_HOSTNAME: usize = 253;
/// Longest hostname label.
pub const MAX_LABEL: usize = 63;

/// Why a value was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ValueError {
    /// Nothing there.
    #[error("empty value")]
    Empty,
    /// Longer than the cap.
    #[error("longer than {max} bytes")]
    TooLong {
        /// The cap.
        max: usize,
    },
    /// Starts with `-` (would read as an option).
    #[error("starts with '-'")]
    LeadingDash,
    /// A label ends with `-`.
    #[error("a label ends with '-'")]
    TrailingDash,
    /// A control character (escape sequences, NUL, …).
    #[error("contains a control character")]
    Control,
    /// Whitespace.
    #[error("contains whitespace")]
    Whitespace,
    /// A byte outside ASCII (IDN must arrive as `xn--` punycode).
    #[error("contains non-ASCII characters")]
    NonAscii,
    /// A character outside letters, digits, `-` and `.`.
    #[error("contains {0:?}")]
    BadChar(char),
    /// An empty label (`a..b`, leading `.`).
    #[error("has an empty label")]
    EmptyLabel,
    /// A label over [`MAX_LABEL`].
    #[error("has a label longer than {MAX_LABEL} bytes")]
    LabelTooLong,
    /// The last label is a decimal or hex number (looks like an IP address).
    #[error("ends in a numeric label")]
    NumericTld,
    /// Not an IP address.
    #[error("not an IP address")]
    NotAnIp,
    /// Not a port in `1..=65535`.
    #[error("not a port (1-65535)")]
    NotAPort,
    /// Not an absolute `http`/`https` URL ([`http_url`]).
    #[error("not an http(s) URL")]
    NotAUrl,
    /// A URL with `user:password@` in its authority.
    #[error("has user information in its authority")]
    UserInfo,
}

/// Parses an IP address strictly (see the module docs).
pub fn ip(s: &str) -> Result<IpAddr, ValueError> {
    if s.is_empty() {
        return Err(ValueError::Empty);
    }
    let ip: IpAddr = s.parse().map_err(|_| ValueError::NotAnIp)?;
    Ok(ip.to_canonical())
}

/// Checks a hostname in strict LDH form and returns it lower-cased, without
/// a trailing root dot.
pub fn hostname(s: &str) -> Result<String, ValueError> {
    if s.is_empty() {
        return Err(ValueError::Empty);
    }
    // Character classes first, so the reason names the worst problem.
    for c in s.chars() {
        if c.is_control() {
            return Err(ValueError::Control);
        }
        if c.is_whitespace() {
            return Err(ValueError::Whitespace);
        }
        if !c.is_ascii() {
            return Err(ValueError::NonAscii);
        }
    }
    if s.starts_with('-') {
        return Err(ValueError::LeadingDash);
    }
    if let Some(c) = s
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '.'))
    {
        return Err(ValueError::BadChar(c));
    }
    let name = s.strip_suffix('.').unwrap_or(s);
    if name.len() > MAX_HOSTNAME {
        return Err(ValueError::TooLong { max: MAX_HOSTNAME });
    }
    let mut last = "";
    for label in name.split('.') {
        if label.is_empty() {
            return Err(ValueError::EmptyLabel);
        }
        if label.len() > MAX_LABEL {
            return Err(ValueError::LabelTooLong);
        }
        if label.starts_with('-') {
            return Err(ValueError::LeadingDash);
        }
        if label.ends_with('-') {
            return Err(ValueError::TrailingDash);
        }
        last = label;
    }
    if looks_numeric(last) {
        return Err(ValueError::NumericTld);
    }
    Ok(name.to_ascii_lowercase())
}

/// Whether an IPv4 parser (`inet_aton`, WHATWG URL) would read `label` as
/// a number: all decimal digits, or `0x`/`0X` and hex digits.
fn looks_numeric(label: &str) -> bool {
    let hex = label
        .strip_prefix("0x")
        .or_else(|| label.strip_prefix("0X"));
    match hex {
        Some(h) => h.bytes().all(|b| b.is_ascii_hexdigit()),
        None => label.bytes().all(|b| b.is_ascii_digit()),
    }
}

/// Checks a port number.
pub fn port(n: u32) -> Result<u16, ValueError> {
    match u16::try_from(n) {
        Ok(p) if p != 0 => Ok(p),
        _ => Err(ValueError::NotAPort),
    }
}

/// Parses a port given as canonical decimal text (digits only, no sign,
/// spaces or leading zero).
pub fn port_str(s: &str) -> Result<u16, ValueError> {
    if s.is_empty() {
        return Err(ValueError::Empty);
    }
    if s.len() > 5 || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ValueError::NotAPort);
    }
    s.parse::<u32>()
        .map_err(|_| ValueError::NotAPort)
        .and_then(port)
}

/// Longest URL [`http_url`] accepts.
pub const MAX_URL: usize = 2048;

/// An absolute `http(s)` URL that passed [`http_url`]: every part checked,
/// in canonical form.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HttpUrl {
    /// `http` or `https`.
    pub scheme: Scheme,
    /// A canonical IP (no brackets) or a validated, lower-cased hostname.
    pub host: String,
    /// The port, explicit or the scheme's default.
    pub port: u16,
    /// Path and query (`/a?b`), always starting with `/`; no fragment.
    pub target: String,
}

impl HttpUrl {
    /// Where a request for it goes.
    pub fn net_target(&self) -> Target {
        Target::new(self.scheme, self.host.clone(), self.port)
    }
}

impl fmt::Display for HttpUrl {
    /// `scheme://authority/target`, the default port left out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.net_target(), self.target)
    }
}

/// Parses an absolute `http`/`https` URL strictly, for URLs a tool
/// reported (ffuf hits) before they are stored or requested again:
///
/// - at most [`MAX_URL`] bytes, every byte visible ASCII (`!`..`~`): no
///   whitespace, control characters or raw non-ASCII, so the target can
///   never break a request line;
/// - scheme `http` or `https` (any case), then `://`;
/// - no `user:password@`; the host is an IP ([`ip`]; IPv6 in brackets,
///   no zone) or a [`hostname`]; the port, if given, is [`port_str`];
/// - the fragment is dropped; an empty path becomes `/`.
pub fn http_url(s: &str) -> Result<HttpUrl, ValueError> {
    if s.is_empty() {
        return Err(ValueError::Empty);
    }
    if s.len() > MAX_URL {
        return Err(ValueError::TooLong { max: MAX_URL });
    }
    for c in s.chars() {
        if c.is_control() {
            return Err(ValueError::Control);
        }
        if c.is_whitespace() {
            return Err(ValueError::Whitespace);
        }
        if !c.is_ascii() {
            return Err(ValueError::NonAscii);
        }
    }
    let (scheme, rest) = s.split_once("://").ok_or(ValueError::NotAUrl)?;
    let scheme = Scheme::from_bytes(scheme.as_bytes()).ok_or(ValueError::NotAUrl)?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return Err(ValueError::UserInfo);
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (addr, after) = v6.split_once(']').ok_or(ValueError::NotAUrl)?;
        if !addr.contains(':') {
            return Err(ValueError::NotAUrl);
        }
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':').ok_or(ValueError::NotAUrl)?),
        };
        (ip(addr)?.to_string(), port)
    } else {
        let (h, p) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        let host = match ip(h) {
            Ok(a) if a.is_ipv4() => a.to_string(),
            Ok(_) => return Err(ValueError::NotAUrl),
            Err(_) => hostname(h)?,
        };
        (host, p)
    };
    let port = match port {
        Some(p) => port_str(p)?,
        None => scheme.default_port(),
    };
    let tail = tail.split('#').next().unwrap_or_default();
    let target = if tail.starts_with('/') {
        tail.to_owned()
    } else {
        format!("/{tail}")
    };
    Ok(HttpUrl {
        scheme,
        host,
        port,
        target,
    })
}

/// An untrusted value for messages and logs: at most `max` characters,
/// control characters as `\u{..}` escapes.
pub fn preview(s: &str, max: usize) -> impl fmt::Display + '_ {
    struct P<'a>(&'a str, usize);
    impl fmt::Display for P<'_> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            for (i, c) in self.0.chars().enumerate() {
                if i == self.1 {
                    return f.write_str("…");
                }
                if c.is_control() {
                    write!(f, "{}", c.escape_unicode())?;
                } else {
                    write!(f, "{c}")?;
                }
            }
            Ok(())
        }
    }
    P(s, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_urls_are_strict() {
        let u = http_url("HTTPS://WWW.Example:8443/a/b?c=d#frag").unwrap();
        assert_eq!(u.scheme, Scheme::Https);
        assert_eq!(u.host, "www.example");
        assert_eq!(u.port, 8443);
        assert_eq!(u.target, "/a/b?c=d");
        assert_eq!(u.to_string(), "https://www.example:8443/a/b?c=d");
        let u = http_url("http://192.0.2.10").unwrap();
        assert_eq!((u.port, u.target.as_str()), (80, "/"));
        assert_eq!(u.to_string(), "http://192.0.2.10/");
        let u = http_url("http://[2001:DB8::1]:8080?q").unwrap();
        assert_eq!(u.host, "2001:db8::1");
        assert_eq!(u.target, "/?q");
        assert_eq!(u.to_string(), "http://[2001:db8::1]:8080/?q");
        assert_eq!(
            http_url("https://a.example:443/x").unwrap().to_string(),
            "https://a.example/x"
        );
        for bad in [
            "",
            "ftp://a.example/",
            "http:/a.example/",
            "a.example/x",
            "http://user:pw@a.example/",
            "http://a.example/x y",
            "http://a.example/x\r\nHost: evil",
            "http://a.example/\u{1b}]52;c;x\u{7}",
            "http://bücher.example/",
            "http://-oX/",
            "http://a.example:0/",
            "http://a.example:080/",
            "http://a.example:65536/",
            "http://[::1/",
            "http://[192.0.2.1]/",
            "http://[fe80::1%eth0]/",
            "http://::1/",
            "http://010.0.0.1/",
            "http://a_b.example/",
        ] {
            assert!(http_url(bad).is_err(), "{bad:?} accepted");
        }
        let long = format!("http://a.example/{}", "a".repeat(MAX_URL));
        assert_eq!(http_url(&long), Err(ValueError::TooLong { max: MAX_URL }));
    }

    #[test]
    fn hostile_hostnames_fail() {
        let long = format!("{}.example", "a".repeat(300));
        let long_ok_labels = ["abcdefghij"; 30].join(".");
        let long_label = format!("{}.example", "a".repeat(MAX_LABEL + 1));
        let cases: &[(&str, ValueError)] = &[
            ("-oX /tmp/x", ValueError::Whitespace),
            ("-oX", ValueError::LeadingDash),
            (";rm -rf ~", ValueError::Whitespace),
            (";rm", ValueError::BadChar(';')),
            ("--script=evil", ValueError::LeadingDash),
            ("a\x1b]52;c;aGVsbG8=\x07", ValueError::Control),
            ("foo bar", ValueError::Whitespace),
            (&long, ValueError::TooLong { max: MAX_HOSTNAME }),
            (&long_label, ValueError::LabelTooLong),
            (&long_ok_labels, ValueError::TooLong { max: MAX_HOSTNAME }),
            ("", ValueError::Empty),
            ("a\0b", ValueError::Control),
            ("bücher.example", ValueError::NonAscii),
            ("a/b", ValueError::BadChar('/')),
            ("a\\b", ValueError::BadChar('\\')),
            ("a:b", ValueError::BadChar(':')),
            ("$(id).example", ValueError::BadChar('$')),
            ("`id`", ValueError::BadChar('`')),
            ("a|b", ValueError::BadChar('|')),
            ("under_score.example", ValueError::BadChar('_')),
            ("a..b", ValueError::EmptyLabel),
            (".a", ValueError::EmptyLabel),
            ("a.-b.example", ValueError::LeadingDash),
            ("a-.example", ValueError::TrailingDash),
            ("1.2.3.4", ValueError::NumericTld),
            ("example.123", ValueError::NumericTld),
            ("1.2.3.4.5", ValueError::NumericTld),
            ("1.2.3.4.", ValueError::NumericTld),
            ("127.0.0.0x1", ValueError::NumericTld),
            ("0x7f", ValueError::NumericTld),
            ("a.0X", ValueError::NumericTld),
            ("www.-example.com", ValueError::LeadingDash),
            ("www.example.-com", ValueError::LeadingDash),
            ("www.example.com-", ValueError::TrailingDash),
            ("xn--", ValueError::TrailingDash),
            ("a..", ValueError::EmptyLabel),
            (".", ValueError::EmptyLabel),
            ("fe80::1%eth0", ValueError::BadChar(':')),
            ("a%eth0", ValueError::BadChar('%')),
            ("a\tb", ValueError::Control),
            ("a\u{200b}b", ValueError::NonAscii),
            ("a\u{2028}b", ValueError::Whitespace),
        ];
        for (name, want) in cases {
            assert_eq!(hostname(name).as_ref(), Err(want), "{name:?}");
        }
    }

    #[test]
    fn good_hostnames_pass_lowercased() {
        assert_eq!(hostname("WWW.Example.COM").unwrap(), "www.example.com");
        assert_eq!(hostname("host5.isp.example.").unwrap(), "host5.isp.example");
        assert_eq!(hostname("localhost").unwrap(), "localhost");
        assert_eq!(
            hostname("xn--bcher-kva.example").unwrap(),
            "xn--bcher-kva.example"
        );
        assert_eq!(hostname("a-b.1c.example").unwrap(), "a-b.1c.example");
        // A hex-looking label is fine anywhere but last; `0xg` is no number.
        assert_eq!(hostname("0x7f.example").unwrap(), "0x7f.example");
        assert_eq!(hostname("host.0xg").unwrap(), "host.0xg");
        assert_eq!(hostname("1.2.3.4a").unwrap(), "1.2.3.4a");
        let label = "a".repeat(MAX_LABEL);
        assert!(hostname(&format!("{label}.example")).is_ok());
        let max = [label.as_str(); 4].join(".");
        assert_eq!(max.len(), 255);
        assert!(hostname(&max).is_err());
        let fits = format!("{}.{}", [label.as_str(); 3].join("."), "a".repeat(61));
        assert_eq!(fits.len(), MAX_HOSTNAME);
        assert!(hostname(&fits).is_ok());
    }

    #[test]
    fn ips_parse_strictly() {
        assert_eq!(ip("192.0.2.1").unwrap().to_string(), "192.0.2.1");
        assert_eq!(ip("2001:db8::1").unwrap().to_string(), "2001:db8::1");
        // Canonical forms: RFC 5952 IPv6, IPv4-mapped as IPv4.
        assert_eq!(
            ip("2001:DB8:0:0:0:0:0:1").unwrap().to_string(),
            "2001:db8::1"
        );
        assert_eq!(ip("::ffff:192.0.2.1").unwrap().to_string(), "192.0.2.1");
        assert_eq!(ip("::ffff:c000:201").unwrap().to_string(), "192.0.2.1");
        assert_eq!(ip("::192.0.2.1").unwrap().to_string(), "::c000:201");
        for bad in [
            "",
            " 192.0.2.1",
            "192.0.2.1 ",
            "[::1]",
            "fe80::1%eth0",
            "010.0.0.1",
            "1.2.3",
            "0x7f.0.0.1",
            "-1.2.3.4",
            "192.0.2.256",
            "127.1",
            "1.2.3.4.5",
            "+1.2.3.4",
            "192.0.2.1%eth0",
            "::1%1",
            "[fe80::1%eth0]",
            "example.com",
        ] {
            assert!(ip(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ports() {
        assert_eq!(port(1), Ok(1));
        assert_eq!(port(65_535), Ok(65_535));
        assert_eq!(port(0), Err(ValueError::NotAPort));
        assert_eq!(port(65_536), Err(ValueError::NotAPort));
        assert_eq!(port_str("443"), Ok(443));
        for bad in [
            "",
            "0",
            "+1",
            "-1",
            " 1",
            "65536",
            "1e3",
            "0x50",
            "99999999999",
            "080",
            "00443",
            "1 ",
            "\u{0661}",
        ] {
            assert!(port_str(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn preview_escapes_and_cuts() {
        assert_eq!(preview("a\x1bb", 10).to_string(), "a\\u{1b}b");
        assert_eq!(preview("abcdef", 3).to_string(), "abc…");
    }
}
