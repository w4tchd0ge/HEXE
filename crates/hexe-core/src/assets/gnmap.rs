//! nmap's grepable output (`-oG`, `.gnmap`) into the same [`NmapRun`] the
//! XML reader produces.
//!
//! ```text
//! # Nmap 7.94 scan initiated Thu Oct 29 10:12:01 2026 as: nmap -sV -oA x 192.0.2.10
//! Host: 192.0.2.10 (www.example)<TAB>Status: Up
//! Host: 192.0.2.10 (www.example)<TAB>Ports: 22/open/tcp//ssh//OpenSSH 9.6 (protocol 2.0)/, 443/open/tcp//ssl|http//nginx/<TAB>Ignored State: closed (998)
//! # Nmap done at Thu Oct 29 10:12:40 2026 -- 1 IP address (1 host up) scanned in 39.12 seconds
//! ```
//!
//! Fields are tab-separated (`<TAB>` above); a port entry is seven `/`-terminated fields
//! (`port/state/proto/owner/service/rpc/version/`; nmap writes a `/`
//! inside the version as `|`), entries separated by `, `. A service
//! `ssl|http` is `http` with tunnel `ssl`. Grepable output has no separate
//! product, version and extra info: the whole version text lands in
//! [`NmapPort::product`], which the import only uses to fill a field the
//! XML has not set. Lines of one host (Status, Ports) are merged by IP.
//! The same [`NmapLimits`] apply as to XML (including the parsed-memory
//! budget, [`NmapLimits::max_parsed_bytes`]); a malformed port entry
//! refuses the file. Port numbers are canonical decimal only (no sign,
//! space or leading zero; `0` is let through and dropped by the import,
//! like the XML's).

use std::collections::HashMap;

use crate::tools::ToolError;
use crate::tools::{NmapAddress, NmapHost, NmapHostname, NmapLimits, NmapOs, NmapPort, NmapRun};

fn parse_err(message: impl Into<String>) -> ToolError {
    ToolError::parse("gnmap", message.into())
}

fn cut(mut s: String, max: usize) -> String {
    crate::tools::nmap_cut(&mut s, max);
    s
}

fn opt(s: &str, max: usize) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| cut(s.to_owned(), max))
}

/// Parses grepable nmap output with the default [`NmapLimits`].
pub fn parse_gnmap(input: &[u8]) -> Result<NmapRun, ToolError> {
    parse_gnmap_with(input, &NmapLimits::default())
}

/// Parses grepable nmap output within `limits`.
pub fn parse_gnmap_with(input: &[u8], limits: &NmapLimits) -> Result<NmapRun, ToolError> {
    let mut run = NmapRun::default();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut recognised = false;
    let mut used = 0usize;
    let mut charge = |bytes: usize| -> Result<(), ToolError> {
        used = used.saturating_add(bytes);
        if used > limits.max_parsed_bytes {
            return Err(parse_err(format!(
                "report too large to load (over {} MiB parsed)",
                limits.max_parsed_bytes / (1024 * 1024)
            )));
        }
        Ok(())
    };
    for (n, raw) in input.split(|b| *b == b'\n').enumerate() {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("# Nmap ") {
            recognised = true;
            if let Some((version, tail)) = rest.split_once(" scan initiated ") {
                run.scanner = Some("nmap".to_owned());
                run.version = opt(version, limits.max_field);
                match tail.split_once(" as: ") {
                    Some((when, args)) => {
                        run.start_str = opt(when, limits.max_field);
                        run.args = opt(args, limits.max_field);
                    }
                    None => run.start_str = opt(tail, limits.max_field),
                }
            }
            continue;
        }
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let Some(rest) = line.strip_prefix("Host: ") else {
            return Err(parse_err(format!(
                "line {}: not a grepable nmap line",
                n + 1
            )));
        };
        recognised = true;
        let mut fields = rest.split('\t');
        let head = fields.next().unwrap_or_default();
        let (addr, name) = match head.split_once(' ') {
            Some((addr, name)) => (addr, name.trim()),
            None => (head, ""),
        };
        let name = name
            .strip_prefix('(')
            .and_then(|n| n.strip_suffix(')'))
            .unwrap_or(name);
        if addr.is_empty() {
            return Err(parse_err(format!("line {}: host without address", n + 1)));
        }
        let at = match index.get(addr) {
            Some(&i) => i,
            None => {
                if run.hosts.len() >= limits.max_hosts {
                    return Err(parse_err(format!("more than {} hosts", limits.max_hosts)));
                }
                let addrtype = if addr.contains(':') { "ipv6" } else { "ipv4" };
                charge(size_of::<NmapHost>() + size_of::<NmapAddress>() + addr.len())?;
                run.hosts.push(NmapHost {
                    addresses: vec![NmapAddress {
                        addr: cut(addr.to_owned(), limits.max_field),
                        addrtype: addrtype.to_owned(),
                    }],
                    ..NmapHost::default()
                });
                let i = run.hosts.len() - 1;
                index.insert(addr.to_owned(), i);
                i
            }
        };
        // `at` was just looked up or pushed.
        let Some(host) = run.hosts.get_mut(at) else {
            continue;
        };
        if !name.is_empty()
            && host.hostnames.len() < limits.max_hostnames
            && !host.hostnames.iter().any(|h| h.name == name)
        {
            charge(size_of::<NmapHostname>() + name.len())?;
            host.hostnames.push(NmapHostname {
                name: cut(name.to_owned(), limits.max_field),
                kind: None,
            });
        }
        for field in fields {
            let (key, value) = field.split_once(": ").unwrap_or((field, ""));
            match key {
                "Status" => host.state = opt(&value.to_ascii_lowercase(), limits.max_field),
                "Ports" => {
                    let before = host.ports.len();
                    ports(value, host, limits)
                        .map_err(|e| parse_err(format!("line {}: {e}", n + 1)))?;
                    let added: usize = host.ports.get(before..).map_or(0, |new| {
                        new.iter()
                            .map(|p| size_of::<NmapPort>() + port_text(p))
                            .sum()
                    });
                    charge(added)?;
                }
                "OS" => {
                    host.os = opt(value, limits.max_field).map(|name| NmapOs {
                        name,
                        ..NmapOs::default()
                    });
                }
                _ => {}
            }
        }
    }
    if !recognised {
        return Err(parse_err("not a grepable nmap file"));
    }
    Ok(run)
}

/// Text bytes held by a parsed port.
fn port_text(p: &NmapPort) -> usize {
    p.protocol.len()
        + p.state.len()
        + [&p.service, &p.product, &p.tunnel]
            .iter()
            .map(|f| f.as_ref().map_or(0, String::len))
            .sum::<usize>()
}

/// A grepable port number: digits only, no sign, space or leading zero
/// (`0` itself passes; the import drops it).
fn port_number(s: &str) -> Option<u16> {
    let ok = !s.is_empty()
        && s.len() <= 5
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'));
    ok.then(|| s.parse().ok()).flatten()
}

/// Reads the `Ports:` field into `host`.
fn ports(mut rest: &str, host: &mut NmapHost, limits: &NmapLimits) -> Result<(), String> {
    loop {
        rest = rest.trim_start_matches([',', ' ']);
        if rest.is_empty() {
            return Ok(());
        }
        let mut f = [""; 7];
        for slot in &mut f {
            let Some(i) = rest.find('/') else {
                return Err("truncated port entry".to_owned());
            };
            *slot = &rest[..i];
            rest = &rest[i + 1..];
        }
        let [port, state, proto, _owner, service, _rpc, version] = f;
        let Some(port) = port_number(port) else {
            return Err(format!(
                "bad port number {:?}",
                port.chars().take(16).collect::<String>()
            ));
        };
        if host.ports.len() >= limits.max_ports_per_host {
            return Err(format!(
                "more than {} ports on one host",
                limits.max_ports_per_host
            ));
        }
        let (tunnel, service) = match service.split_once('|') {
            Some((t, s)) => (opt(t, limits.max_field), s),
            None => (None, service),
        };
        host.ports.push(NmapPort {
            protocol: cut(proto.to_owned(), limits.max_field),
            port,
            state: cut(state.to_owned(), limits.max_field),
            service: opt(service, limits.max_field),
            product: opt(version, limits.max_field),
            tunnel,
            ..NmapPort::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_lines_merge_and_ports_parse() {
        let doc = b"# Nmap 7.94 scan initiated Thu Oct 29 10:12:01 2026 as: nmap -sV -oA x 192.0.2.10\n\
Host: 192.0.2.10 (www.example)\tStatus: Up\n\
Host: 192.0.2.10 (www.example)\tPorts: 22/open/tcp//ssh//OpenSSH 9.6, Debian (protocol 2.0)/, 443/open/tcp//ssl|http//nginx/, 53/open|filtered/udp//domain///\tIgnored State: closed (997)\tOS: Linux 5.X\r\n\
Host: 2001:db8::1 ()\tStatus: Down\n\
# Nmap done at Thu Oct 29 10:12:40 2026 -- 2 IP addresses (1 host up) scanned in 39.12 seconds\n";
        let run = parse_gnmap(doc).unwrap();
        assert_eq!(run.version.as_deref(), Some("7.94"));
        assert_eq!(run.args.as_deref(), Some("nmap -sV -oA x 192.0.2.10"));
        assert_eq!(run.start_str.as_deref(), Some("Thu Oct 29 10:12:01 2026"));
        assert_eq!(run.hosts.len(), 2);
        let h = &run.hosts[0];
        assert!(h.is_up());
        assert_eq!(h.hostnames[0].name, "www.example");
        assert_eq!(h.os.as_ref().unwrap().name, "Linux 5.X");
        assert_eq!(h.ports.len(), 3);
        assert_eq!(
            h.ports[0].product.as_deref(),
            Some("OpenSSH 9.6, Debian (protocol 2.0)")
        );
        assert_eq!(h.ports[1].tunnel.as_deref(), Some("ssl"));
        assert_eq!(h.ports[1].service.as_deref(), Some("http"));
        assert_eq!(h.ports[2].state, "open|filtered");
        assert_eq!(h.ports[2].product, None);
        let v6 = &run.hosts[1];
        assert!(!v6.is_up());
        assert_eq!(v6.addresses[0].addrtype, "ipv6");
        assert!(v6.hostnames.is_empty());
    }

    #[test]
    fn malformed_is_refused() {
        assert!(parse_gnmap(b"").is_err());
        assert!(parse_gnmap(b"hello\n").is_err());
        assert!(parse_gnmap(b"Host: 10.0.0.1 ()\tPorts: 22/open/tcp//ssh").is_err());
        assert!(parse_gnmap(b"Host: 10.0.0.1 ()\tPorts: x/open/tcp//ssh///").is_err());
        assert!(parse_gnmap(b"Host: \tStatus: Up").is_err());
        // Port numbers are canonical decimal only.
        for bad in ["+22", "022", "22 ", "-1", "65536", ""] {
            let line = format!("Host: 10.0.0.1 ()\tPorts: {bad}/open/tcp/////");
            assert!(parse_gnmap(line.as_bytes()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn caps() {
        let limits = NmapLimits {
            max_hosts: 1,
            max_ports_per_host: 1,
            ..NmapLimits::default()
        };
        assert!(parse_gnmap_with(
            b"Host: 10.0.0.1 ()\tStatus: Up\nHost: 10.0.0.2 ()\tStatus: Up",
            &limits
        )
        .is_err());
        assert!(parse_gnmap_with(
            b"Host: 10.0.0.1 ()\tPorts: 1/open/tcp/////, 2/open/tcp/////",
            &limits
        )
        .is_err());
        assert!(parse_gnmap_with(
            b"Host: 10.0.0.1 ()\tStatus: Up\nHost: 10.0.0.1 ()\tPorts: 1/open/tcp/////",
            &limits
        )
        .is_ok());
    }

    #[test]
    fn parsed_memory_is_budgeted() {
        let limits = NmapLimits {
            max_parsed_bytes: 64 * 1024,
            ..NmapLimits::default()
        };
        // ~16 bytes of text per port, ~250 bytes parsed: refused, not grown.
        let ports = (1..=2000)
            .map(|p| format!("{p}/open/tcp/////"))
            .collect::<Vec<_>>()
            .join(", ");
        let doc = format!("Host: 10.0.0.1 ()\tPorts: {ports}\n");
        let err = parse_gnmap_with(doc.as_bytes(), &limits).unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
        assert_eq!(
            parse_gnmap(doc.as_bytes()).unwrap().hosts[0].ports.len(),
            2000
        );
    }

    proptest::proptest! {
        #[test]
        fn hostile_lines_never_panic_and_stay_capped(
            lines in proptest::collection::vec(
                proptest::prop_oneof![
                    "Host: 192\\.0\\.2\\.[0-9] \\([a-z]{0,3}\\)\tPorts: ([0-9]{1,6}/open/tcp//ssl\\|http//x/,? ?){0,5}",
                    "Host: [\\x20-\\x7eé]{0,20}(\t(Ports|Status|OS): [0-9/,| é]{0,30}){0,3}",
                    "# Nmap \\PC{0,30}",
                ],
                0..12,
            ),
            tail in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..64),
        ) {
            let limits = NmapLimits {
                max_hosts: 3,
                max_ports_per_host: 4,
                ..NmapLimits::default()
            };
            let mut doc = lines.join("\n").into_bytes();
            if let Ok(run) = parse_gnmap_with(&doc, &limits) {
                proptest::prop_assert!(run.hosts.len() <= 3);
                proptest::prop_assert!(run.hosts.iter().all(|h| h.ports.len() <= 4));
            }
            doc.extend(tail);
            let _ = parse_gnmap_with(&doc, &limits);
        }
    }
}
