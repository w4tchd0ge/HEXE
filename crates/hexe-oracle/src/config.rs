//! The server configuration (`config.toml`, every table `deny_unknown_fields`
//! so a typo is a positioned error, never silently ignored).
//!
//! ```toml
//! domain = "oast.example.com"
//! public_ipv4 = "203.0.113.10"
//! state_dir = "/var/lib/hexe-oracle"
//! api_token_file = "/etc/hexe-oracle/token"   # optional: required to register
//!
//! [listen]            # omit a key to turn that service off
//! dns = "0.0.0.0:53"  # UDP and TCP
//! http = "0.0.0.0:80"
//! https = "0.0.0.0:443"
//! smtp = "0.0.0.0:25"
//! smtps = "0.0.0.0:465"
//!
//! [tls]
//! cert = "/etc/hexe-oracle/fullchain.pem"
//! key = "/etc/hexe-oracle/privkey.pem"
//! ```

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::dns::{labels_of, Zone};
use crate::responses;
use crate::store::Limits;

/// Largest `[responses] max_client_bytes`: a client's list, as JSON, must
/// stay under the hexe client's 16 MiB response cap.
pub const MAX_LIST_BYTES: usize = 8 << 20;

/// Largest `max_http_request_bytes` / `max_smtp_bytes`: one recorded
/// interaction, as JSON, must stay under the hexe client's 16 MiB response
/// cap.
pub const MAX_RECORD_BYTES: usize = 4 << 20;

/// A configuration problem.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// Why.
        source: std::io::Error,
    },
    /// TOML syntax or an unknown key (positioned).
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
    /// A value is out of range or inconsistent.
    #[error("{0}")]
    Invalid(String),
}

/// `[listen]`: where each service binds (`None` = off).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listen {
    /// DNS over UDP and TCP (same address).
    pub dns: Option<SocketAddr>,
    /// DNS over TCP when it must differ from `dns`.
    pub dns_tcp: Option<SocketAddr>,
    /// Cleartext HTTP.
    pub http: Option<SocketAddr>,
    /// HTTPS (needs `[tls]`); also serves the polling API.
    pub https: Option<SocketAddr>,
    /// SMTP (STARTTLS offered when `[tls]` is set).
    pub smtp: Option<SocketAddr>,
    /// Implicit-TLS SMTP (needs `[tls]`).
    pub smtps: Option<SocketAddr>,
}

/// `[tls]`: the certificate chain and key, PEM.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsFiles {
    /// The certificate chain (leaf first).
    pub cert: PathBuf,
    /// The private key (PKCS#8, PKCS#1 or SEC1).
    pub key: PathBuf,
}

/// One static TXT record.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TxtRecord {
    /// Owner name (inside the zone).
    pub name: String,
    /// Value (≤1 KiB).
    pub value: String,
}

/// `[dns]`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DnsSection {
    /// TTL of answers (seconds; 0 = never cached, so every lookup reaches us).
    pub ttl: u32,
    /// Name server host names (default `ns1.<domain>`, `ns2.<domain>`).
    pub ns: Vec<String>,
    /// SOA RNAME (default `hostmaster.<domain>`).
    pub hostmaster: Option<String>,
    /// A file whose non-empty lines are served as TXT for
    /// `_acme-challenge.<domain>` (certbot DNS-01 manual hook).
    pub acme_txt_file: Option<PathBuf>,
    /// Static TXT records.
    pub txt: Vec<TxtRecord>,
}

/// `[api]`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ApiSection {
    /// Serve the polling API over cleartext HTTP too (only behind a TLS
    /// terminating proxy or on loopback; the secret key crosses the wire).
    pub allow_plain_http: bool,
}

/// `[responses]`: custom responses of payload links ([`responses`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ResponsesSection {
    /// Whether clients may set them. Unset: only with an access token,
    /// because without one a stranger could host content on this domain.
    pub enabled: Option<bool>,
    /// Links with a custom response per client.
    pub max_per_client: usize,
    /// Links with a custom response in all.
    pub max_total: usize,
    /// Bytes of one body.
    pub max_body_bytes: usize,
    /// Bytes of all responses of one client, as JSON.
    pub max_client_bytes: usize,
    /// Bytes of all responses of all clients, as JSON.
    pub max_total_bytes: usize,
}

impl Default for ResponsesSection {
    fn default() -> Self {
        let l = responses::Limits::default();
        Self {
            enabled: None,
            max_per_client: l.per_client,
            max_total: l.total,
            max_body_bytes: l.body_bytes,
            max_client_bytes: l.client_bytes,
            max_total_bytes: l.total_bytes,
        }
    }
}

/// Whether clients may set custom responses, or why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomResponses {
    /// They may, within these limits.
    On(responses::Limits),
    /// `[responses] enabled = false`.
    SwitchedOff,
    /// Not switched on, and there is no access token.
    NoAccessToken,
}

/// `[limits]` (see [`Limits`] and the rate limits below).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LimitsSection {
    /// Seconds an interaction is kept.
    pub retention_secs: u64,
    /// Interactions kept per client.
    pub max_interactions_per_client: usize,
    /// Interactions kept in all.
    pub max_interactions: usize,
    /// Bytes of interaction data kept in all.
    pub max_stored_bytes: usize,
    /// Registrations kept.
    pub max_registrations: usize,
    /// Seconds a registration lives without a poll.
    pub registration_ttl_secs: u64,
    /// Recorded hits per second per source address.
    pub hits_per_sec_per_ip: f64,
    /// Burst of recorded hits per source address.
    pub hit_burst_per_ip: f64,
    /// Full DNS answers over UDP per second per source address; over it a
    /// source gets truncated empty answers (every other query) or nothing.
    pub dns_per_sec_per_ip: f64,
    /// Burst of full DNS answers over UDP per source address.
    pub dns_burst_per_ip: f64,
    /// API calls per second per source address.
    pub api_per_sec_per_ip: f64,
    /// Burst of API calls per source address.
    pub api_burst_per_ip: f64,
    /// Open TCP connections in all (per service).
    pub max_connections: usize,
    /// Open TCP connections per source address (per service).
    pub max_connections_per_ip: usize,
    /// Largest HTTP request kept (bytes; the rest is read and dropped).
    pub max_http_request_bytes: usize,
    /// Largest SMTP transcript kept (bytes).
    pub max_smtp_bytes: usize,
    /// Seconds a TCP connection may stay idle.
    pub idle_timeout_secs: u64,
    /// Seconds a TCP connection may live in all.
    pub session_timeout_secs: u64,
}

impl Default for LimitsSection {
    fn default() -> Self {
        let l = Limits::default();
        Self {
            retention_secs: l.retention.as_secs(),
            max_interactions_per_client: l.per_client,
            max_interactions: l.total,
            max_stored_bytes: l.total_bytes,
            max_registrations: l.registrations,
            registration_ttl_secs: l.registration_ttl.as_secs(),
            hits_per_sec_per_ip: 20.0,
            hit_burst_per_ip: 200.0,
            dns_per_sec_per_ip: 100.0,
            dns_burst_per_ip: 200.0,
            api_per_sec_per_ip: 5.0,
            api_burst_per_ip: 30.0,
            max_connections: 512,
            max_connections_per_ip: 32,
            max_http_request_bytes: 1 << 20,
            max_smtp_bytes: 256 << 10,
            idle_timeout_secs: 30,
            session_timeout_secs: 120,
        }
    }
}

/// The file as written.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    /// The delegated domain.
    pub domain: String,
    /// Public IPv4 address of this server (A answers).
    pub public_ipv4: Option<Ipv4Addr>,
    /// Public IPv6 address (AAAA answers).
    pub public_ipv6: Option<Ipv6Addr>,
    /// Where registrations are kept (`None`: memory only).
    pub state_dir: Option<PathBuf>,
    /// A file holding the access token clients must send to register.
    pub api_token_file: Option<PathBuf>,
    /// Listeners.
    #[serde(default)]
    pub listen: Listen,
    /// Certificate.
    pub tls: Option<TlsFiles>,
    /// DNS answers.
    #[serde(default)]
    pub dns: DnsSection,
    /// Polling API.
    #[serde(default)]
    pub api: ApiSection,
    /// Custom responses.
    #[serde(default)]
    pub responses: ResponsesSection,
    /// Limits.
    #[serde(default)]
    pub limits: LimitsSection,
}

/// The validated configuration the server runs with.
#[derive(Clone)]
pub struct Config {
    /// The zone.
    pub zone: Zone,
    /// The domain, lower case.
    pub domain: String,
    /// Listeners.
    pub listen: Listen,
    /// Certificate files.
    pub tls: Option<TlsFiles>,
    /// Access token for registering (`None`: open registration).
    pub api_token: Option<String>,
    /// API over cleartext HTTP.
    pub api_plain_http: bool,
    /// The DNS-01 TXT file.
    pub acme_txt_file: Option<PathBuf>,
    /// Registrations directory.
    pub state_dir: Option<PathBuf>,
    /// Custom responses of payload links.
    pub responses: CustomResponses,
    /// Store limits.
    pub store: Limits,
    /// Rate and connection limits, timeouts.
    pub limits: LimitsSection,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("domain", &self.domain)
            .field("listen", &self.listen)
            .field("tls", &self.tls)
            .field("api_token", &self.api_token.as_ref().map(|_| "<redacted>"))
            .field("api_plain_http", &self.api_plain_http)
            .field("responses", &self.responses)
            .field("state_dir", &self.state_dir)
            .finish_non_exhaustive()
    }
}

fn valid_host(name: &str) -> bool {
    let labels = labels_of(name);
    !labels.is_empty()
        && name.len() <= 253
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

impl Config {
    /// Reads and validates `path`.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        let file: ConfigFile = toml::from_str(&text)?;
        Self::from_file(file)
    }

    /// Validates a parsed file (reads the token file, if any).
    pub fn from_file(file: ConfigFile) -> Result<Self, ConfigError> {
        let invalid = |m: String| ConfigError::Invalid(m);
        let domain = file
            .domain
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if !valid_host(&domain) {
            return Err(invalid(format!(
                "domain {domain:?} is not an ASCII (punycode) host name"
            )));
        }
        if domain.parse::<IpAddr>().is_ok() {
            return Err(invalid("domain must be a name, not an IP address".into()));
        }
        let in_zone = |n: &str| {
            let n = n.trim_end_matches('.').to_ascii_lowercase();
            n == domain || n.ends_with(&format!(".{domain}"))
        };
        let ns: Vec<String> = if file.dns.ns.is_empty() {
            vec![format!("ns1.{domain}"), format!("ns2.{domain}")]
        } else {
            file.dns.ns.clone()
        };
        for n in &ns {
            if !valid_host(n) {
                return Err(invalid(format!("[dns] ns {n:?} is not a host name")));
            }
        }
        let hostmaster = file
            .dns
            .hostmaster
            .clone()
            .unwrap_or_else(|| format!("hostmaster.{domain}"));
        if !valid_host(&hostmaster) {
            return Err(invalid("[dns] hostmaster is not a host name".into()));
        }
        let mut txt = Vec::new();
        for r in &file.dns.txt {
            if !valid_host(&r.name) || !in_zone(&r.name) {
                return Err(invalid(format!(
                    "[[dns.txt]] name {:?} is not inside {domain}",
                    r.name
                )));
            }
            if r.value.len() > 1024 {
                return Err(invalid("[[dns.txt]] value is longer than 1 KiB".into()));
            }
            txt.push((labels_of(&r.name), r.value.clone()));
        }
        if file.public_ipv4.is_none() && file.public_ipv6.is_none() && file.listen.dns.is_some() {
            return Err(invalid(
                "set public_ipv4 (and/or public_ipv6): DNS answers point at it".into(),
            ));
        }
        let needs_tls = file.listen.https.is_some() || file.listen.smtps.is_some();
        if needs_tls && file.tls.is_none() {
            return Err(invalid(
                "[listen] https / smtps need a [tls] cert and key".into(),
            ));
        }
        let api_token = match &file.api_token_file {
            None => None,
            Some(p) => {
                let t = std::fs::read_to_string(p).map_err(|source| ConfigError::Read {
                    path: p.clone(),
                    source,
                })?;
                let t = t.trim().to_owned();
                if t.is_empty() || t.len() > 512 || t.bytes().any(|b| b.is_ascii_control()) {
                    return Err(invalid(
                        "api_token_file must hold one line of 1..512 printable characters".into(),
                    ));
                }
                Some(t)
            }
        };
        let l = &file.limits;
        if l.max_interactions_per_client == 0 || l.max_interactions == 0 || l.max_registrations == 0
        {
            return Err(invalid("[limits] counts must be at least 1".into()));
        }
        if l.max_http_request_bytes > MAX_RECORD_BYTES || l.max_smtp_bytes > MAX_RECORD_BYTES {
            return Err(invalid(format!(
                "[limits] max_http_request_bytes and max_smtp_bytes are at most {MAX_RECORD_BYTES} \
                 (one interaction must fit a poll answer)"
            )));
        }
        let r = &file.responses;
        if r.max_per_client == 0 || r.max_total == 0 {
            return Err(invalid("[responses] counts must be at least 1".into()));
        }
        if r.max_body_bytes > responses::MAX_BODY || r.max_client_bytes > MAX_LIST_BYTES {
            return Err(invalid(format!(
                "[responses] max_body_bytes is at most {} and max_client_bytes at most {MAX_LIST_BYTES}",
                responses::MAX_BODY
            )));
        }
        let custom = match (r.enabled, &api_token) {
            (Some(false), _) => CustomResponses::SwitchedOff,
            (None, None) => CustomResponses::NoAccessToken,
            (Some(true), _) | (None, Some(_)) => CustomResponses::On(responses::Limits {
                per_client: r.max_per_client,
                total: r.max_total,
                body_bytes: r.max_body_bytes,
                client_bytes: r.max_client_bytes,
                total_bytes: r.max_total_bytes,
            }),
        };
        let store = Limits {
            retention: Duration::from_secs(l.retention_secs.max(60)),
            per_client: l.max_interactions_per_client,
            total: l.max_interactions,
            total_bytes: l.max_stored_bytes.max(1 << 20),
            registrations: l.max_registrations,
            registration_ttl: Duration::from_secs(l.registration_ttl_secs.max(3600)),
            per_poll: 500,
            per_poll_bytes: crate::store::POLL_BYTES,
        };
        let serial = u32::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(1),
        )
        .unwrap_or(1);
        let zone = Zone {
            domain: labels_of(&domain),
            ipv4: file.public_ipv4,
            ipv6: file.public_ipv6,
            ns: ns.iter().map(|n| labels_of(n)).collect(),
            hostmaster: labels_of(&hostmaster),
            ttl: file.dns.ttl,
            serial,
            txt,
        };
        Ok(Self {
            zone,
            domain,
            listen: file.listen,
            tls: file.tls,
            api_token,
            api_plain_http: file.api.allow_plain_http,
            responses: custom,
            acme_txt_file: file.dns.acme_txt_file,
            state_dir: file.state_dir,
            store,
            limits: file.limits,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn parse(text: &str) -> Result<Config, ConfigError> {
        let file: ConfigFile = toml::from_str(text)?;
        Config::from_file(file)
    }

    #[test]
    fn minimal_config_loads_with_defaults() {
        let c = parse(
            "domain = \"OAST.Example.\"\npublic_ipv4 = \"203.0.113.1\"\n[listen]\ndns = \"127.0.0.1:5353\"\n",
        )
        .unwrap();
        assert_eq!(c.domain, "oast.example");
        assert_eq!(c.zone.ns.len(), 2);
        assert_eq!(c.zone.ttl, 0);
        assert!(c.api_token.is_none());
    }

    #[test]
    fn unknown_keys_and_bad_values_are_refused() {
        let e = parse("domain = \"a.b\"\nbogus = 1\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("bogus"), "{e}");
        assert!(parse("domain = \"1.2.3.4\"\n").is_err());
        assert!(parse("domain = \"bad domain\"\n").is_err());
        assert!(parse("domain = \"a.b\"\n[listen]\ndns = \"127.0.0.1:53\"\n").is_err());
        assert!(parse("domain = \"a.b\"\n[listen]\nhttps = \"127.0.0.1:443\"\n").is_err());
        let e = parse("domain = \"a.b\"\n[[dns.txt]]\nname = \"x.other\"\nvalue = \"v\"\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("inside"), "{e}");
        let e = parse("domain = \"a.b\"\n[limits]\nmax_http_request_bytes = 16777216\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("at most"), "{e}");
        assert!(parse("domain = \"a.b\"\n[limits]\nmax_smtp_bytes = 4194305\n").is_err());
    }

    #[test]
    fn the_shipped_example_parses() {
        let file: ConfigFile =
            toml::from_str(include_str!("../deploy/config.example.toml")).unwrap();
        assert_eq!(file.domain, "oast.example.com");
        assert!(file.listen.https.is_some() && file.tls.is_some());
        assert_eq!(file.limits.max_interactions, 100_000);
        // It shows the defaults.
        let (shown, default) = (file.responses, ResponsesSection::default());
        assert_eq!(format!("{shown:?}"), format!("{default:?}"));
    }

    // Without a token anyone can register: hosting content on the domain
    // then has to be the operator's explicit choice.
    #[test]
    fn custom_responses_need_a_token_or_the_operators_yes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tok");
        std::fs::write(&p, "t\n").unwrap();
        let token = format!("api_token_file = {:?}\n", p.display().to_string());
        let set = |token: &str, enabled: &str| {
            parse(&format!(
                "domain = \"a.b\"\n{token}[responses]\n{enabled}\n"
            ))
            .unwrap()
            .responses
        };
        let on = CustomResponses::On(responses::Limits::default());
        assert_eq!(set("", ""), CustomResponses::NoAccessToken);
        assert_eq!(set("", "enabled = true"), on);
        assert_eq!(set(&token, ""), on);
        assert_eq!(set(&token, "enabled = false"), CustomResponses::SwitchedOff);
        for bad in [
            "max_per_client = 0",
            "max_total = 0",
            "max_body_bytes = 1048577",
            "max_client_bytes = 8388609",
            "enable = true",
        ] {
            let text = format!("domain = \"a.b\"\n[responses]\n{bad}\n");
            assert!(parse(&text).is_err(), "{bad}");
        }
    }

    #[test]
    fn token_file_is_read_and_debug_redacts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tok");
        std::fs::write(&p, "s3cret-token\n").unwrap();
        let c = parse(&format!(
            "domain = \"a.b\"\napi_token_file = {:?}\n",
            p.display().to_string()
        ))
        .unwrap();
        assert_eq!(c.api_token.as_deref(), Some("s3cret-token"));
        assert!(!format!("{c:?}").contains("s3cret"));
    }
}
