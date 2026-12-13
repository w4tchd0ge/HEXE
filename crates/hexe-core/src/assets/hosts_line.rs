//! Certificate names and the hosts-file line built from them (playtest I2,
//! I3).
//!
//! A TLS result's subject and alternative names are the scanned server's
//! text. They are shown (escaped by the caller) and may be copied as a
//! hosts-file line, `<ip> <name> [<name>…]`, or as the shell command that
//! appends that line. HEXE never runs the command, and the names never
//! reach it unchecked:
//!
//! - a name is kept only when it is a **host name** ([`is_host_name`]):
//!   ASCII letters, digits, `-`, `_` and `.`, labels of 1 to 63 bytes that
//!   neither start nor end with `-`, at most 253 bytes. Nothing a shell or
//!   the hosts file reads specially (quotes, spaces, `;`, `$`, backticks,
//!   newlines, `#`) can be in one. Other names are **refused, not
//!   escaped**, and counted;
//! - a wildcard (`*.example.com`) names no host a hosts file can hold: it
//!   is skipped and counted apart;
//! - the address is an IPv4 or IPv6 address the caller already parsed;
//! - the command still single-quotes the line, so the checked names are
//!   quoted as well.

use std::net::IpAddr;

use super::tls::TlsCert;

/// Most names read out of one certificate.
pub const MAX_CERT_NAMES: usize = 256;
/// Most names put in one hosts-file line.
pub const MAX_LINE_NAMES: usize = 64;

/// What a name in a certificate is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// A host name a hosts file can hold.
    Host,
    /// A wildcard (`*.example.com`).
    Wildcard,
    /// An IP address.
    Address,
    /// Anything else (spaces, quotes, shell characters, an e-mail, a URI).
    Other,
}

/// True for a DNS host name a hosts file and a shell both read as one
/// plain word (see the module text for the exact rule).
pub fn is_host_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 253 {
        return false;
    }
    name.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

/// What `name` is.
pub fn name_kind(name: &str) -> NameKind {
    if name.parse::<IpAddr>().is_ok() {
        return NameKind::Address;
    }
    if let Some(rest) = name.strip_prefix("*.") {
        if is_host_name(rest) {
            return NameKind::Wildcard;
        }
    }
    if is_host_name(name) {
        NameKind::Host
    } else {
        NameKind::Other
    }
}

/// The alternative names of `cert`, in order, without their type prefix
/// (`DNS:`, `IP Address:`), duplicates dropped, at most
/// [`MAX_CERT_NAMES`]. The text is still the server's: escape it to draw.
pub fn alt_names(cert: &TlsCert) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(raw) = cert.alt_names.as_deref() else {
        return out;
    };
    for part in raw.split(',') {
        let part = part.trim();
        let name = ["DNS:", "IP Address:", "IP:"]
            .iter()
            .find_map(|p| part.strip_prefix(p))
            .unwrap_or(part)
            .trim();
        if name.is_empty() || out.iter().any(|n| n == name) {
            continue;
        }
        if out.len() >= MAX_CERT_NAMES {
            break;
        }
        out.push(name.to_owned());
    }
    out
}

/// The subject's name: sslscan prints the common name; an OpenSSL-style
/// subject (`/C=US/CN=shop.example`, `C = US, CN = shop.example`) gives
/// its `CN`.
pub fn subject_name(cert: &TlsCert) -> Option<String> {
    let subject = cert.subject.as_deref()?.trim();
    if subject.is_empty() {
        return None;
    }
    let cn = subject
        .split(['/', ','])
        .filter_map(|part| part.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("CN"))
        .map(|(_, v)| v.trim());
    Some(cn.unwrap_or(subject).to_owned())
}

/// Every name of `cert`: the subject's, then the alternative names not
/// already listed.
pub fn cert_names(cert: &TlsCert) -> Vec<String> {
    let mut out: Vec<String> = subject_name(cert).into_iter().collect();
    for n in alt_names(cert) {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// A hosts-file line built from a scanned address and certificate names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostsLine {
    /// `<ip> <name> [<name>…]`.
    pub line: String,
    /// The names in the line.
    pub names: Vec<String>,
    /// Wildcard names left out.
    pub wildcards: usize,
    /// Names refused: not host names (quotes, spaces, shell characters).
    pub refused: usize,
    /// Host names left out because the line already held
    /// [`MAX_LINE_NAMES`].
    pub cut: usize,
    /// Every name left out and why, in the certificate's order (the
    /// three counts above by name, then the addresses and the repeats),
    /// so that whoever is shown the line can be shown what is not in it
    /// (QA-2914) and every name given is either in [`Self::names`] or
    /// here (QA-2919). The text is the server's: escape it to draw.
    pub left_out: Vec<(String, LeftOut)>,
}

/// Why a name is not in a [`HostsLine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    /// A wildcard names no host a hosts file can hold.
    Wildcard,
    /// Not a host name: refused, never escaped into shape.
    Refused,
    /// A host name past [`MAX_LINE_NAMES`].
    Cut,
    /// An IP address: not a name, a hosts file maps names to one.
    Address,
    /// The same host name again (in another case): in the line once.
    Repeat,
}

impl LeftOut {
    /// True when leaving the name out hides nothing a reader of the line
    /// must see first: an address, or a name the line already holds.
    pub fn harmless(self) -> bool {
        matches!(self, LeftOut::Address | LeftOut::Repeat)
    }
}

/// Why no line could be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostsLineError {
    /// No name is a plain host name.
    #[error("no host name to add{}", left_out(*wildcards, *refused))]
    NoNames {
        /// Wildcard names left out.
        wildcards: usize,
        /// Names refused.
        refused: usize,
    },
}

fn left_out(wildcards: usize, refused: usize) -> String {
    let mut parts = Vec::new();
    if wildcards > 0 {
        parts.push(format!("{wildcards} wildcard"));
    }
    if refused > 0 {
        parts.push(format!("{refused} not a host name"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    }
}

impl HostsLine {
    /// Builds the line for `address` from `names`: host names only, lower
    /// case, each once; addresses are not names. Whatever is not in the
    /// line is in [`Self::left_out`] with its reason.
    pub fn new<'a>(
        address: IpAddr,
        names: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, HostsLineError> {
        let mut kept: Vec<String> = Vec::new();
        let (mut wildcards, mut refused, mut cut) = (0, 0, 0);
        let mut left_out: Vec<(String, LeftOut)> = Vec::new();
        for name in names {
            match name_kind(name) {
                NameKind::Host => {
                    let given = name;
                    let name = name.to_ascii_lowercase();
                    if kept.contains(&name) {
                        left_out.push((given.to_owned(), LeftOut::Repeat));
                        continue;
                    }
                    if kept.len() >= MAX_LINE_NAMES {
                        cut += 1;
                        left_out.push((name, LeftOut::Cut));
                    } else {
                        kept.push(name);
                    }
                }
                NameKind::Wildcard => {
                    wildcards += 1;
                    left_out.push((name.to_owned(), LeftOut::Wildcard));
                }
                NameKind::Address => left_out.push((name.to_owned(), LeftOut::Address)),
                NameKind::Other => {
                    refused += 1;
                    left_out.push((name.to_owned(), LeftOut::Refused));
                }
            }
        }
        if kept.is_empty() {
            return Err(HostsLineError::NoNames { wildcards, refused });
        }
        Ok(Self {
            line: format!("{address} {}", kept.join(" ")),
            names: kept,
            wildcards,
            refused,
            cut,
            left_out,
        })
    }

    /// The command that appends the line to `/etc/hosts`. HEXE only
    /// copies it. The line holds an address, spaces and checked host names
    /// (no `'`), so the single quotes around it cannot be closed from
    /// inside; that is asserted, and a line that somehow held one yields
    /// no command.
    pub fn command(&self) -> Option<String> {
        let plain = self
            .line
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b' '));
        plain.then(|| format!("echo '{}' | sudo tee -a /etc/hosts", self.line))
    }

    /// What was left out, for the toast: ` · 1 wildcard skipped · 2 not
    /// host names, refused`; empty when nothing was.
    pub fn note(&self) -> String {
        let mut out = String::new();
        if self.wildcards > 0 {
            out.push_str(&format!(
                " · {} wildcard{} skipped",
                self.wildcards,
                if self.wildcards == 1 { "" } else { "s" }
            ));
        }
        if self.refused > 0 {
            out.push_str(&format!(
                " · {} not {}, refused",
                self.refused,
                if self.refused == 1 {
                    "a host name"
                } else {
                    "host names"
                }
            ));
        }
        if self.cut > 0 {
            out.push_str(&format!(" · {} more left out", self.cut));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cert(subject: &str, alt: &str) -> TlsCert {
        TlsCert {
            subject: Some(subject.to_owned()),
            alt_names: Some(alt.to_owned()),
            ..TlsCert::default()
        }
    }

    fn ip() -> IpAddr {
        "192.0.2.10".parse().unwrap()
    }

    #[test]
    fn alt_names_are_split_and_deduplicated() {
        let c = cert(
            "shop.example",
            "DNS:shop.example, DNS:www.shop.example,IP Address:192.0.2.10, DNS:*.shop.example, DNS:shop.example",
        );
        assert_eq!(
            alt_names(&c),
            [
                "shop.example",
                "www.shop.example",
                "192.0.2.10",
                "*.shop.example"
            ]
        );
        assert_eq!(
            cert_names(&c),
            [
                "shop.example",
                "www.shop.example",
                "192.0.2.10",
                "*.shop.example"
            ]
        );
        assert!(alt_names(&TlsCert::default()).is_empty());
        let many = (0..1000)
            .map(|i| format!("DNS:h{i}.example"))
            .collect::<Vec<_>>()
            .join(", ");
        assert_eq!(alt_names(&cert("x", &many)).len(), MAX_CERT_NAMES);
    }

    #[test]
    fn the_subject_gives_its_common_name() {
        assert_eq!(
            subject_name(&cert("shop.example", "")).as_deref(),
            Some("shop.example")
        );
        assert_eq!(
            subject_name(&cert("/C=US/O=Shop/CN=shop.example", "")).as_deref(),
            Some("shop.example")
        );
        assert_eq!(
            subject_name(&cert("C = US, CN = shop.example", "")).as_deref(),
            Some("shop.example")
        );
        assert_eq!(subject_name(&cert("  ", "")), None);
    }

    #[test]
    fn a_line_holds_the_address_and_the_host_names() {
        let l = HostsLine::new(
            ip(),
            [
                "Shop.Example",
                "www.shop.example",
                "shop.example",
                "192.0.2.10",
            ],
        )
        .unwrap();
        assert_eq!(l.line, "192.0.2.10 shop.example www.shop.example");
        assert_eq!(
            l.command().as_deref(),
            Some("echo '192.0.2.10 shop.example www.shop.example' | sudo tee -a /etc/hosts")
        );
        assert_eq!(l.note(), "");
        let v6 = HostsLine::new("2001:db8::1".parse().unwrap(), ["shop.example"]).unwrap();
        assert_eq!(v6.line, "2001:db8::1 shop.example");
        assert!(v6.command().is_some());
    }

    #[test]
    fn wildcards_are_skipped_with_a_note() {
        let l = HostsLine::new(ip(), ["*.shop.example", "shop.example"]).unwrap();
        assert_eq!(l.line, "192.0.2.10 shop.example");
        assert_eq!(l.wildcards, 1);
        assert_eq!(l.note(), " · 1 wildcard skipped");
        assert_eq!(
            l.left_out,
            [("*.shop.example".to_owned(), LeftOut::Wildcard)]
        );
        // QA-2914: every name left out is kept by name, so a preview can
        // list it: wildcards, refused names, host names past the cap.
        let many: Vec<String> = (0..MAX_LINE_NAMES + 2)
            .map(|i| format!("h{i}.example"))
            .collect();
        let mut names: Vec<&str> = many.iter().map(String::as_str).collect();
        names.insert(1, "a b;id");
        let l = HostsLine::new(ip(), names).unwrap();
        assert_eq!((l.names.len(), l.cut, l.refused), (MAX_LINE_NAMES, 2, 1));
        assert_eq!(
            l.left_out,
            [
                ("a b;id".to_owned(), LeftOut::Refused),
                (format!("h{MAX_LINE_NAMES}.example"), LeftOut::Cut),
                (format!("h{}.example", MAX_LINE_NAMES + 1), LeftOut::Cut),
            ]
        );
        let e = HostsLine::new(ip(), ["*.shop.example"]).unwrap_err();
        assert_eq!(e.to_string(), "no host name to add (1 wildcard)");
    }

    /// QA-2919: every name given is in the line or in the left-out list
    /// with its reason, so a preview's counts add up: an address (it was
    /// dropped without a word) and a name repeated in another case too.
    #[test]
    fn every_name_is_in_the_line_or_left_out() {
        let given = [
            "shop.example",
            "127.0.0.1",
            "*.shop.example",
            "SHOP.example",
            "2001:db8::7",
            "bad name!.test",
            "www.shop.example",
        ];
        let l = HostsLine::new(ip(), given).unwrap();
        assert_eq!(l.line, "192.0.2.10 shop.example www.shop.example");
        assert_eq!(
            l.left_out,
            [
                ("127.0.0.1".to_owned(), LeftOut::Address),
                ("*.shop.example".to_owned(), LeftOut::Wildcard),
                ("SHOP.example".to_owned(), LeftOut::Repeat),
                ("2001:db8::7".to_owned(), LeftOut::Address),
                ("bad name!.test".to_owned(), LeftOut::Refused),
            ]
        );
        assert_eq!(l.names.len() + l.left_out.len(), given.len());
        // The toast's note still counts what a reader must know of only.
        assert_eq!(
            l.note(),
            " · 1 wildcard skipped · 1 not a host name, refused"
        );
        assert!(LeftOut::Address.harmless() && LeftOut::Repeat.harmless());
        assert!(
            !LeftOut::Wildcard.harmless()
                && !LeftOut::Refused.harmless()
                && !LeftOut::Cut.harmless()
        );
    }

    /// A hostile certificate cannot put shell or hosts-file syntax in the
    /// copied text: such names are refused, never escaped.
    #[test]
    fn hostile_names_are_refused_not_escaped() {
        let long_label = "a".repeat(64);
        let long_name = format!("{}example", "a.".repeat(130));
        let hostile = [
            "a'; rm -rf ~; echo '",
            "a b.example",
            "a;id",
            "$(id).example",
            "`id`.example",
            "a\nb.example",
            "a\r\n10.0.0.1 bank.example",
            "a\tb",
            "a\"b",
            "a#b",
            "a|b",
            "a&b",
            "a>b",
            "a\\b",
            "-leading.example",
            "trailing-.example",
            "double..dot",
            ".leading.dot",
            "*.*.example",
            "*",
            "a*.example",
            "ünï.example",
            "",
            long_label.as_str(),
            long_name.as_str(),
        ];
        for name in hostile {
            assert!(!is_host_name(name), "{name:?}");
            assert!(
                matches!(name_kind(name), NameKind::Other),
                "{name:?}: {:?}",
                name_kind(name)
            );
            let e = HostsLine::new(ip(), [name]);
            assert!(e.is_err(), "{name:?}");
        }
        let mut names: Vec<&str> = hostile.to_vec();
        names.push("good.example");
        let l = HostsLine::new(ip(), names).unwrap();
        assert_eq!(l.line, "192.0.2.10 good.example");
        assert_eq!(l.refused, hostile.len());
        let cmd = l.command().unwrap();
        assert_eq!(
            cmd,
            "echo '192.0.2.10 good.example' | sudo tee -a /etc/hosts"
        );
        assert_eq!(cmd.matches('\'').count(), 2);
        assert!(l.note().contains("not host names, refused"), "{}", l.note());
        // A line that held a quote anyway yields no command at all.
        let forged = HostsLine {
            line: "192.0.2.10 a'b".into(),
            ..l
        };
        assert_eq!(forged.command(), None);
    }

    #[test]
    fn a_long_list_is_cut_and_says_so() {
        let names: Vec<String> = (0..100).map(|i| format!("h{i}.example")).collect();
        let l = HostsLine::new(ip(), names.iter().map(String::as_str)).unwrap();
        assert_eq!(l.names.len(), MAX_LINE_NAMES);
        assert_eq!(l.cut, 36);
        assert!(l.note().contains("36 more left out"));
    }
}
