//! The interactsh JSON wire format and its mapping to [`Interaction`].
//!
//! Requests:
//!
//! - `POST /register` `{"public-key", "secret-key", "correlation-id"}`
//! - `GET /poll?id=<correlation>&secret=<secret-key>` →
//!   `{"data": [..], "extra": [..], "aes_key": ".."}`
//! - `POST /deregister` `{"correlation-id", "secret-key"}`
//!
//! Errors come back as non-200 statuses with `{"error": ".."}`.
//!
//! An interaction is `{"protocol", "unique-id", "full-id", "q-type",
//! "raw-request", "raw-response", "smtp-from", "remote-address",
//! "timestamp"}`. Everything in it is server-controlled; [`map_interaction`]
//! derives the payload (and so the custom data) from the hostname the
//! target actually used, checks it belongs to our correlation id, and caps
//! every field.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, SystemTime};

use ring::digest;
use serde::{Deserialize, Serialize};

use super::super::payload::encode_base32;
use super::super::{
    CorrelationId, DnsDetails, DnsQueryType, HttpDetails, HttpProtocol, Interaction, InteractionId,
    InteractionKind, Payload, PayloadId, ServerLocation, SmtpDetails, SmtpProtocol,
};
use crate::http::HttpMessage;

/// Cap on `raw-request` / `raw-response` (longer values are truncated).
pub const MAX_RAW_FIELD: usize = 4 << 20;
/// Cap on id / address / type fields (longer values are ignored).
pub const MAX_SHORT_FIELD: usize = 1024;

/// `POST /register` body.
#[derive(Debug, Serialize)]
pub struct RegisterRequest<'a> {
    /// Base64 of the PEM public key.
    #[serde(rename = "public-key")]
    pub public_key: &'a str,
    /// The poll secret.
    #[serde(rename = "secret-key")]
    pub secret_key: &'a str,
    /// Our correlation id.
    #[serde(rename = "correlation-id")]
    pub correlation_id: &'a str,
}

/// `POST /deregister` body.
#[derive(Debug, Serialize)]
pub struct DeregisterRequest<'a> {
    /// Our correlation id.
    #[serde(rename = "correlation-id")]
    pub correlation_id: &'a str,
    /// The poll secret.
    #[serde(rename = "secret-key")]
    pub secret_key: &'a str,
}

/// `GET /poll` response.
#[derive(Debug, Default, Deserialize)]
pub struct PollResponse {
    /// Encrypted interactions.
    #[serde(default)]
    pub data: Option<Vec<String>>,
    /// Plaintext interactions some servers add.
    #[serde(default)]
    pub extra: Option<Vec<String>>,
    /// The wrapped AES key.
    #[serde(default)]
    pub aes_key: Option<String>,
}

/// An error body.
#[derive(Debug, Default, Deserialize)]
pub struct ErrorResponse {
    /// The server's message.
    #[serde(default)]
    pub error: Option<String>,
}

/// One interaction as the server sends it.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct WireInteraction {
    /// `dns`, `http`, `smtp`, `ldap`, `ftp`, `smb`, `responder`, …
    #[serde(default)]
    pub protocol: Option<String>,
    /// The 33-char payload id the server matched.
    #[serde(rename = "unique-id", default)]
    pub unique_id: Option<String>,
    /// The labels up to and including the matched one.
    #[serde(rename = "full-id", default)]
    pub full_id: Option<String>,
    /// DNS query type mnemonic.
    #[serde(rename = "q-type", default)]
    pub q_type: Option<String>,
    /// Request dump (HTTP request, DNS message text, SMTP data).
    #[serde(rename = "raw-request", default)]
    pub raw_request: Option<String>,
    /// Response dump.
    #[serde(rename = "raw-response", default)]
    pub raw_response: Option<String>,
    /// SMTP envelope sender.
    #[serde(rename = "smtp-from", default)]
    pub smtp_from: Option<String>,
    /// Client address (`ip` or `ip:port`).
    #[serde(rename = "remote-address", default)]
    pub remote_address: Option<String>,
    /// RFC 3339 timestamp.
    #[serde(default)]
    pub timestamp: Option<String>,
}

/// Why an interaction was not mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// A protocol K1 has no kind for (LDAP, FTP, SMB, responder, …).
    Unsupported,
    /// No payload id of ours could be found.
    Foreign,
    /// Not decodable JSON / missing protocol.
    Malformed,
}

/// Parses decrypted JSON and maps it (see [`map_interaction`]).
pub fn parse_interaction(
    plaintext: &[u8],
    correlation: &CorrelationId,
    domain: &ServerLocation,
) -> Result<Interaction, Skip> {
    let wire: WireInteraction = serde_json::from_slice(plaintext).map_err(|_| Skip::Malformed)?;
    map_interaction(&wire, plaintext, correlation, domain)
}

/// Maps a wire interaction to an [`Interaction`].
///
/// `plaintext` is the decrypted JSON; its hash becomes the interaction id
/// (interactsh has no per-interaction id), so a re-delivered hit keeps its
/// id and K4 can dedup it.
pub fn map_interaction(
    wire: &WireInteraction,
    plaintext: &[u8],
    correlation: &CorrelationId,
    domain: &ServerLocation,
) -> Result<Interaction, Skip> {
    let protocol = short(&wire.protocol).ok_or(Skip::Malformed)?;
    let kind = match protocol.to_ascii_lowercase().as_str() {
        "dns" => InteractionKind::Dns,
        "http" | "https" => InteractionKind::Http,
        "smtp" | "smtps" => InteractionKind::Smtp,
        _ => return Err(Skip::Unsupported),
    };
    let raw_request = raw(&wire.raw_request);
    let raw_response = raw(&wire.raw_response);

    let (payload_id, custom_data) =
        locate_payload(kind, wire, raw_request, correlation, domain).ok_or(Skip::Foreign)?;

    let (client_ip, client_port) = parse_remote(short(&wire.remote_address).unwrap_or_default());
    let stamp = short(&wire.timestamp).and_then(parse_timestamp);

    let mut interaction = Interaction {
        no_server_time: stamp.is_none(),
        id: interaction_id(plaintext),
        kind,
        at: stamp.unwrap_or_else(SystemTime::now),
        client_ip,
        client_port,
        dns: None,
        http: None,
        smtp: None,
        payload_id,
        custom_data,
        server: Some(domain.clone()),
        provider: None,
    };
    match kind {
        InteractionKind::Dns => {
            let qtype = short(&wire.q_type)
                .and_then(DnsQueryType::from_mnemonic)
                .unwrap_or(DnsQueryType::Unknown(0));
            interaction.dns = Some(DnsDetails {
                qtype,
                // interactsh sends the decoded message as text, not the wire
                // packet; we keep those bytes verbatim.
                raw_query: raw_request.as_bytes().to_vec(),
            });
        }
        InteractionKind::Http => {
            interaction.http = Some(HttpDetails {
                // interactsh does not say whether the hit came over TLS.
                protocol: if protocol.eq_ignore_ascii_case("https") {
                    HttpProtocol::Https
                } else {
                    HttpProtocol::Http
                },
                request: HttpMessage::request(raw_request.as_bytes().to_vec()),
                response: (!raw_response.is_empty())
                    .then(|| HttpMessage::response(raw_response.as_bytes().to_vec())),
            });
        }
        InteractionKind::Smtp => {
            let mut conversation = String::new();
            if let Some(from) = short(&wire.smtp_from).filter(|f| !f.is_empty()) {
                conversation.push_str("MAIL FROM:<");
                conversation.push_str(from);
                conversation.push_str(">\r\n");
            }
            conversation.push_str(raw_request);
            interaction.smtp = Some(SmtpDetails {
                protocol: if protocol.eq_ignore_ascii_case("smtps") {
                    SmtpProtocol::Smtps
                } else {
                    SmtpProtocol::Smtp
                },
                conversation,
            });
        }
    }
    Ok(interaction)
}

/// Finds our payload: for HTTP the request's own `Host` header (and then
/// its path, for literal-IP servers), then the server's `full-id`, then the
/// bare `unique-id` (no custom data). Ids outside our correlation are
/// refused.
fn locate_payload(
    kind: InteractionKind,
    wire: &WireInteraction,
    raw_request: &str,
    correlation: &CorrelationId,
    domain: &ServerLocation,
) -> Option<(PayloadId, Option<String>)> {
    let ours = |(id, custom): (PayloadId, Option<String>)| {
        id.belongs_to(correlation).then_some((id, custom))
    };
    let from_host = |host: &str| -> Option<(PayloadId, Option<String>)> {
        if domain.is_literal_ip {
            return None;
        }
        // A full host (`label.domain[:port]`, the Host header) or the
        // server's domain-less `full-id` (`[sub.]label`). Our payloads put
        // custom data in its own label (`custom.id`); the one-label
        // `<id><custom>` form is still understood.
        let host = host.trim();
        let parse = |h: &str| {
            Payload::parse_from_host_subdomain(h, &domain.address)
                .and_then(ours)
                .or_else(|| Payload::parse_from_host(h, &domain.address).and_then(ours))
        };
        parse(host).or_else(|| parse(&format!("{host}.{}", domain.address)))
    };

    if kind == InteractionKind::Http && !raw_request.is_empty() {
        let req = HttpMessage::request(raw_request.as_bytes().to_vec());
        if let Some(host) = req
            .header_value("host")
            .and_then(|h| std::str::from_utf8(h).ok())
        {
            if host.len() <= MAX_SHORT_FIELD {
                if let Some(found) = from_host(host) {
                    return Some(found);
                }
            }
        }
        if let Some(path) = req.path().and_then(|p| std::str::from_utf8(p).ok()) {
            if let Some(found) = Payload::parse_any(path).and_then(ours) {
                return Some(found);
            }
        }
    }
    if let Some(full) = short(&wire.full_id) {
        if let Some(found) = from_host(full).or_else(|| Payload::parse_any(full).and_then(ours)) {
            return Some(found);
        }
    }
    short(&wire.unique_id)
        .and_then(|u| PayloadId::parse(u.trim()).ok())
        .map(|id| (id, None))
        .and_then(ours)
}

/// A short field, or `None` if missing or over [`MAX_SHORT_FIELD`].
fn short(field: &Option<String>) -> Option<&str> {
    field.as_deref().filter(|s| s.len() <= MAX_SHORT_FIELD)
}

/// A raw field truncated to [`MAX_RAW_FIELD`] on a char boundary.
fn raw(field: &Option<String>) -> &str {
    let s = field.as_deref().unwrap_or_default();
    if s.len() <= MAX_RAW_FIELD {
        return s;
    }
    let mut end = MAX_RAW_FIELD;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default()
}

/// `ip:port`, `[v6]:port` or a bare IP; unspecified address and port 0
/// when unparseable (the hit is still worth showing).
fn parse_remote(s: &str) -> (IpAddr, u16) {
    let s = s.trim();
    if let Ok(sa) = s.parse::<SocketAddr>() {
        return (sa.ip(), sa.port());
    }
    let bare = s
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .unwrap_or(s);
    match bare.parse::<IpAddr>() {
        Ok(ip) => (ip, 0),
        Err(_) => (IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
    }
}

/// RFC 3339 (Go's `time.Time` JSON form) to `SystemTime`; `None` if
/// unparseable or before the epoch.
fn parse_timestamp(s: &str) -> Option<SystemTime> {
    let t = time::OffsetDateTime::parse(s.trim(), &time::format_description::well_known::Rfc3339)
        .ok()?;
    let nanos = u128::try_from(t.unix_timestamp_nanos()).ok()?;
    let secs = u64::try_from(nanos / 1_000_000_000).ok()?;
    let sub = u32::try_from(nanos % 1_000_000_000).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs, sub))
}

/// `ish` + 20 base32 chars of SHA-256 over the decrypted JSON.
fn interaction_id(plaintext: &[u8]) -> InteractionId {
    let hash = digest::digest(&digest::SHA256, plaintext);
    let mut s = encode_base32(hash.as_ref());
    s.truncate(20);
    InteractionId::new(format!("ish{s}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oast::{IdGenerator, SecretKey};
    use proptest::prelude::*;
    use serde_json::json;

    fn setup() -> (CorrelationId, PayloadId, ServerLocation) {
        let corr = SecretKey::from_bytes(&[4; 32]).unwrap().correlation_id();
        let id = IdGenerator::new(corr.clone()).unwrap().next_id().unwrap();
        (corr, id, ServerLocation::new("oast.example"))
    }

    fn parse(
        v: serde_json::Value,
        c: &CorrelationId,
        d: &ServerLocation,
    ) -> Result<Interaction, Skip> {
        parse_interaction(v.to_string().as_bytes(), c, d)
    }

    #[test]
    fn maps_dns() {
        let (c, id, d) = setup();
        let i = parse(
            json!({
                "protocol": "dns",
                "unique-id": id.as_str(),
                "full-id": format!("x.{id}tag"),
                "q-type": "AAAA",
                "raw-request": ";; opcode: QUERY\n",
                "remote-address": "198.51.100.7",
                "timestamp": "2024-05-06T07:08:09.123456789+02:00",
            }),
            &c,
            &d,
        )
        .unwrap();
        assert_eq!(i.kind, InteractionKind::Dns);
        assert_eq!(i.payload_id, id);
        assert_eq!(i.custom_data.as_deref(), Some("tag"));
        assert_eq!(i.client_ip, "198.51.100.7".parse::<IpAddr>().unwrap());
        assert_eq!(i.client_port, 0);
        let dns = i.dns.unwrap();
        assert_eq!(dns.qtype, DnsQueryType::Aaaa);
        assert_eq!(dns.raw_query, b";; opcode: QUERY\n");
        assert_eq!(
            i.at,
            SystemTime::UNIX_EPOCH + Duration::new(1_714_972_089, 123_456_789)
        );
        assert_eq!(i.server, Some(d));
        assert!(i.id.as_str().starts_with("ish"));
    }

    /// What oast.fun sends for `custom.<id>.domain`: `unique-id` is the id,
    /// `full-id` keeps the prefix labels; a QNAME-minimised NS query for
    /// `<id>.domain` carries no custom data and no `q-type` at times.
    #[test]
    fn subdomain_custom_data_from_full_id() {
        let (c, id, d) = setup();
        let i = parse(
            json!({"protocol":"dns","unique-id": id.as_str(),
                   "full-id": format!("hexetest.{id}"), "q-type":"A",
                   "remote-address":"192.0.2.1"}),
            &c,
            &d,
        )
        .unwrap();
        assert_eq!(
            (i.payload_id.clone(), i.custom_data.as_deref()),
            (id.clone(), Some("hexetest"))
        );
        let ns = parse(
            json!({"protocol":"dns","unique-id": id.as_str(), "full-id": id.as_str()}),
            &c,
            &d,
        )
        .unwrap();
        assert_eq!(ns.custom_data, None);
        assert_eq!(ns.dns.unwrap().qtype, DnsQueryType::Unknown(0));
        let req = format!("GET /p HTTP/1.1\r\nHost: tag.{id}.oast.example\r\n\r\n");
        let h = parse(json!({"protocol":"http","raw-request":req}), &c, &d).unwrap();
        assert_eq!(h.custom_data.as_deref(), Some("tag"));
    }

    #[test]
    fn http_custom_data_comes_from_host_header_not_server_fields() {
        let (c, id, d) = setup();
        let req = format!("GET /a HTTP/1.1\r\nHost: {id}real.OAST.example:80\r\n\r\n");
        let i = parse(
            json!({
                "protocol": "http",
                "unique-id": id.as_str(),
                "full-id": format!("{id}forged"),
                "raw-request": req,
                "raw-response": "HTTP/1.1 200 OK\r\n\r\n",
                "remote-address": "[2001:db8::1]:4444",
                "timestamp": "2024-01-01T00:00:00Z",
            }),
            &c,
            &d,
        )
        .unwrap();
        assert_eq!(i.custom_data.as_deref(), Some("real"));
        assert_eq!(i.client_port, 4444);
        let http = i.http.unwrap();
        assert_eq!(http.request.as_bytes(), req.as_bytes());
        assert_eq!(http.protocol, HttpProtocol::Http);
        assert!(http.response.is_some());
    }

    #[test]
    fn literal_ip_server_finds_payload_in_path() {
        let (c, id, _) = setup();
        let d = ServerLocation::new("203.0.113.9");
        let req = format!("GET /{id}abc/x HTTP/1.1\r\nHost: 203.0.113.9\r\n\r\n");
        let i = parse(json!({"protocol":"http","raw-request":req}), &c, &d).unwrap();
        assert_eq!(i.payload_id, id);
        assert_eq!(i.custom_data.as_deref(), Some("abc"));
    }

    #[test]
    fn smtp_and_unique_id_fallback() {
        let (c, id, d) = setup();
        let i = parse(
            json!({"protocol":"smtp","unique-id": id.as_str().to_uppercase(),
                   "raw-request":"DATA\r\n", "smtp-from":"a@b"}),
            &c,
            &d,
        )
        .unwrap();
        assert_eq!(i.kind, InteractionKind::Smtp);
        assert_eq!(i.payload_id, id);
        assert_eq!(i.custom_data, None);
        assert_eq!(i.smtp.unwrap().conversation, "MAIL FROM:<a@b>\r\nDATA\r\n");
        // Missing timestamp: receive time.
        assert!(i.at <= SystemTime::now() && i.no_server_time);
    }

    #[test]
    fn skips() {
        let (c, id, d) = setup();
        assert_eq!(
            parse(json!({"protocol":"ldap","unique-id":id.as_str()}), &c, &d).unwrap_err(),
            Skip::Unsupported
        );
        assert_eq!(
            parse(json!({"unique-id":id.as_str()}), &c, &d).unwrap_err(),
            Skip::Malformed
        );
        let other = IdGenerator::new(SecretKey::from_bytes(&[5; 32]).unwrap().correlation_id())
            .unwrap()
            .next_id()
            .unwrap();
        assert_eq!(
            parse(
                json!({"protocol":"dns","unique-id":other.as_str(),"full-id":other.as_str()}),
                &c,
                &d
            )
            .unwrap_err(),
            Skip::Foreign
        );
        assert_eq!(
            parse_interaction(b"not json", &c, &d).unwrap_err(),
            Skip::Malformed
        );
        assert_eq!(
            parse_interaction(b"[1,2]", &c, &d).unwrap_err(),
            Skip::Malformed
        );
    }

    #[test]
    fn same_plaintext_same_id() {
        let (c, id, d) = setup();
        let v =
            json!({"protocol":"dns","unique-id":id.as_str(),"timestamp":"2024-01-01T00:00:00Z"});
        let a = parse(v.clone(), &c, &d).unwrap();
        let b = parse(v, &c, &d).unwrap();
        assert_eq!(a.id, b.id);
    }

    #[test]
    fn field_helpers() {
        assert_eq!(parse_remote("1.2.3.4:5").1, 5);
        assert_eq!(parse_remote("[::1]").0, "::1".parse::<IpAddr>().unwrap());
        assert_eq!(parse_remote("junk").0, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(parse_timestamp("1969-12-31T23:59:59Z"), None);
        assert_eq!(parse_timestamp("yesterday"), None);
        let long = "é".repeat(MAX_RAW_FIELD / 2 + 1);
        let long = Some(long);
        let cut = raw(&long);
        assert!(cut.len() <= MAX_RAW_FIELD);
        assert_eq!(short(&Some("a".repeat(MAX_SHORT_FIELD + 1))), None);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// Arbitrary bytes never panic.
        #[test]
        fn arbitrary_plaintext_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let (c, _, d) = setup();
            let _ = parse_interaction(&bytes, &c, &d);
        }

        /// Arbitrary string fields never panic and never yield a foreign id.
        #[test]
        fn arbitrary_fields_never_panic(
            protocol in "(dns|http|smtp|ldap|[a-z]{0,6})",
            full in ".{0,80}",
            uid in ".{0,40}",
            qtype in ".{0,8}",
            req in ".{0,200}",
            remote in ".{0,40}",
            ts in ".{0,40}",
        ) {
            let (c, id, d) = setup();
            let full = format!("{full}{}", if full.len() % 2 == 0 { id.as_str() } else { "" });
            let v = json!({"protocol":protocol,"full-id":full,"unique-id":uid,"q-type":qtype,
                           "raw-request":req,"remote-address":remote,"timestamp":ts});
            if let Ok(i) = parse(v, &c, &d) {
                prop_assert!(i.payload_id.belongs_to(&c));
            }
        }
    }
}
