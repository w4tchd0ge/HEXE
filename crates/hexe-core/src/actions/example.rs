//! "Send example request to Recast" (S5): a `GET /` for an HTTP
//! service, built from validated scan values only. Nothing is sent here
//! or by the caller (rule 9: the request opens in a Recast tab).
//!
//! - The connection is pinned to the host's first scanned address (the
//!   one scope is checked on): the target is that IP literal, so the name
//!   is never resolved at send time (user decision, L3/L5 review). A host
//!   without an address connects to its validated name.
//! - `Host` (and, over TLS, the SNI) name the service the way tools do
//!   ([`super::target_name`]: the best-ranked name when it validates),
//!   else the address (IPv6 bracketed), with `:port` unless it is the
//!   scheme's default.
//! - `https` when the service speaks TLS ([`service_is_tls`], or a name
//!   starting with `https` such as `https-alt`).
//!
//! Every value passes [`validate`] and [`guard`] first: a name or address
//! that does not is skipped, and a host left with neither is
//! [`BlockReason::NoAddress`].

use super::def::service_is_tls;
use super::prepare::{guard, BlockReason};
use crate::assets::validate;
use crate::assets::{Host, Proto, Service};
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

/// A request to open in Recast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleRequest {
    /// Where it would go.
    pub target: Target,
    /// The raw request.
    pub request: HttpMessage,
}

/// Whether nmap calls the service a web service (`http`, `https`,
/// `http-proxy`, `ssl/http`, …) on TCP.
pub fn service_is_http(service: &Service) -> bool {
    service.proto == Proto::Tcp
        && service
            .name
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("http"))
}

/// The example `GET /` for `service` on `host` (see the module docs).
pub fn example_request(host: &Host, service: &Service) -> Result<ExampleRequest, BlockReason> {
    if service.host_id != host.id {
        return Err(BlockReason::ServiceNotOnHost);
    }
    if !service_is_http(service) {
        return Err(BlockReason::NotApplicable);
    }
    let port = validate::port(u32::from(service.port)).map_err(|_| BlockReason::NotApplicable)?;
    let ip = host.addresses.first().and_then(|a| {
        let ip = validate::ip(&a.to_string()).ok()?;
        guard(&ip.to_string(), true).ok()?;
        Some(ip)
    });
    let name = super::prepare::target_name(host);
    let https = service_is_tls(service)
        || service
            .name
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().starts_with("https"));
    let scheme = if https { Scheme::Https } else { Scheme::Http };
    let (connect, header) = match (ip, &name) {
        (Some(ip), Some(n)) => (ip.to_string(), n.clone()),
        (Some(ip), None) => (ip.to_string(), ip.to_string()),
        (None, Some(n)) => (n.clone(), n.clone()),
        (None, None) => return Err(BlockReason::NoAddress),
    };
    let mut target = Target::new(scheme, connect, port);
    let authority = Target::new(scheme, header.clone(), port).authority();
    if scheme == Scheme::Https && name.is_some() && target.host != header {
        target.sni_override = Some(header);
    }
    Ok(ExampleRequest {
        target,
        request: crate::recast::template::plain_get_for("/", &authority),
    })
}

/// The URL of the example request: `scheme://authority/` as its `Host`
/// names it, for [`crate::recast::template`] (L7), which pins it to the
/// same address again from the asset host.
pub fn example_url(host: &Host, service: &Service) -> Result<String, BlockReason> {
    let e = example_request(host, service)?;
    let authority = e
        .request
        .header_value("host")
        .map(|v| String::from_utf8_lossy(v).into_owned())
        .unwrap_or_default();
    Ok(format!("{}://{authority}/", e.target.scheme.as_str()))
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::time::SystemTime;

    use super::*;
    use crate::assets::{HostId, Hostname, HostnameSource, ServiceId, Tunnel};

    fn host(ip: Option<&str>, names: &[(&str, HostnameSource, bool)]) -> Host {
        Host {
            id: HostId(1),
            addresses: ip
                .and_then(|a| a.parse::<IpAddr>().ok())
                .into_iter()
                .collect(),
            mac: None,
            hostnames: names
                .iter()
                .map(|(n, s, v)| Hostname {
                    name: (*n).to_owned(),
                    source: *s,
                    validated: *v,
                })
                .collect(),
            os: None,
            os_accuracy: None,
            os_cpe: Vec::new(),
            state: "up".into(),
            scripts: Vec::new(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            last_import: None,
            notes: String::new(),
        }
    }

    fn svc(port: u16, name: &str, tls: bool) -> Service {
        Service {
            source: None,
            id: ServiceId(2),
            host_id: HostId(1),
            proto: Proto::Tcp,
            port,
            state: "open".into(),
            name: Some(name.into()),
            product: None,
            version: None,
            extrainfo: None,
            ostype: None,
            tunnel: tls.then_some(Tunnel::Ssl),
            cpe: Vec::new(),
            scripts: Vec::new(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            last_import: None,
            seen_in_last_import: true,
        }
    }

    fn text(e: &ExampleRequest) -> String {
        String::from_utf8_lossy(e.request.as_bytes()).into_owned()
    }

    #[test]
    fn default_ports_are_left_out_of_host() {
        let h = host(Some("192.0.2.10"), &[]);
        let e = example_request(&h, &svc(80, "http", false)).unwrap();
        assert_eq!(e.target, Target::new(Scheme::Http, "192.0.2.10", 80));
        assert_eq!(
            text(&e),
            "GET / HTTP/1.1\r\nHost: 192.0.2.10\r\nAccept: */*\r\nConnection: close\r\n\r\n"
        );
        let e = example_request(&h, &svc(443, "http", true)).unwrap();
        assert_eq!(e.target.scheme, Scheme::Https);
        assert!(text(&e).contains("\r\nHost: 192.0.2.10\r\n"));
        let e = example_request(&h, &svc(8443, "https-alt", false)).unwrap();
        assert_eq!(e.target.scheme, Scheme::Https);
        assert!(text(&e).contains("\r\nHost: 192.0.2.10:8443\r\n"));
        // http on 443 without TLS keeps the port: it is not https's default.
        let e = example_request(&h, &svc(443, "http", false)).unwrap();
        assert!(text(&e).contains("\r\nHost: 192.0.2.10:443\r\n"));
    }

    #[test]
    fn example_url_names_the_host_header() {
        let h = host(
            Some("192.0.2.10"),
            &[("www.example", HostnameSource::User, true)],
        );
        assert_eq!(
            example_url(&h, &svc(8443, "https-alt", false)),
            Ok("https://www.example:8443/".to_owned())
        );
        let v6 = host(Some("2001:db8::1"), &[]);
        assert_eq!(
            example_url(&v6, &svc(80, "http", false)),
            Ok("http://[2001:db8::1]/".to_owned())
        );
        assert_eq!(
            example_url(&h, &svc(22, "ssh", false)),
            Err(BlockReason::NotApplicable)
        );
    }

    #[test]
    fn names_ipv6_and_hostile_values() {
        let h = host(
            Some("192.0.2.10"),
            &[
                ("-oX /tmp/x", HostnameSource::Ptr, false),
                ("ptr.example", HostnameSource::Ptr, true),
                ("www.example", HostnameSource::User, true),
            ],
        );
        // Pinned to the scanned address; the name only in Host and SNI.
        let e = example_request(&h, &svc(443, "http", true)).unwrap();
        assert_eq!(e.target.host, "192.0.2.10");
        assert_eq!(e.target.sni_override.as_deref(), Some("www.example"));
        assert!(text(&e).contains("\r\nHost: www.example\r\n"));
        // A hostile best-ranked name: the address, never the next name.
        let hostile = host(
            Some("192.0.2.10"),
            &[
                ("-oX /tmp/x", HostnameSource::User, false),
                ("www.example", HostnameSource::Scan, true),
            ],
        );
        let e = example_request(&hostile, &svc(80, "http", false)).unwrap();
        assert_eq!(e.target.host, "192.0.2.10");
        assert!(text(&e).contains("\r\nHost: 192.0.2.10\r\n"));
        let v6 = host(Some("2001:db8::1"), &[]);
        let e = example_request(&v6, &svc(8080, "http-proxy", false)).unwrap();
        assert!(text(&e).contains("\r\nHost: [2001:db8::1]:8080\r\n"));
        let named = host(None, &[("app.example", HostnameSource::User, true)]);
        let e = example_request(&named, &svc(80, "http", false)).unwrap();
        assert_eq!(e.target.host, "app.example");
        // A "validated" flag on a hostile name is not trusted.
        let lying = host(None, &[("a\r\nX: y", HostnameSource::User, true)]);
        assert_eq!(
            example_request(&lying, &svc(80, "http", false)),
            Err(BlockReason::NoAddress)
        );
        assert_eq!(
            example_request(&h, &svc(22, "ssh", false)),
            Err(BlockReason::NotApplicable)
        );
        let mut other = svc(80, "http", false);
        other.host_id = HostId(9);
        assert_eq!(
            example_request(&h, &other),
            Err(BlockReason::ServiceNotOnHost)
        );
    }
}
