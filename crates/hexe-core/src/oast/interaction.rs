//! Recorded out-of-band interactions (DNS / HTTP / SMTP) and their details.
//!
//! Everything here round-trips through serde so K4 can persist interactions
//! with the project. HTTP messages are stored as base64 of their raw bytes
//! (raw bytes stay authoritative; binary bodies survive unchanged).

use std::fmt;
use std::net::IpAddr;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::payload::{PayloadId, ServerLocation};
use crate::http::HttpMessage;

/// Server-assigned id of one interaction (opaque; unique per server).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InteractionId(String);

impl InteractionId {
    /// Wraps a server-provided id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for InteractionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Which protocol the interaction used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InteractionKind {
    /// A DNS lookup.
    Dns,
    /// An HTTP(S) request.
    Http,
    /// An SMTP(S) session.
    Smtp,
}

impl fmt::Display for InteractionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dns => "DNS",
            Self::Http => "HTTP",
            Self::Smtp => "SMTP",
        })
    }
}

/// DNS query type (RR type code). Serialised as the numeric code, so unknown
/// codes and known ones never alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "u16", into = "u16")]
pub enum DnsQueryType {
    /// IPv4 address (1).
    A,
    /// IPv6 address (28).
    Aaaa,
    /// Any / all records (255).
    Any,
    /// CA authorisation (257).
    Caa,
    /// Canonical name (5).
    Cname,
    /// DNSSEC key (48).
    Dnskey,
    /// Delegation signer (43).
    Ds,
    /// Host info (13).
    Hinfo,
    /// HTTPS service binding (65).
    Https,
    /// Mail exchange (15).
    Mx,
    /// Naming authority pointer (35).
    Naptr,
    /// Name server (2).
    Ns,
    /// Pointer (12).
    Ptr,
    /// Start of authority (6).
    Soa,
    /// Service locator (33).
    Srv,
    /// Text (16).
    Txt,
    /// Any other type code.
    Unknown(u16),
}

impl DnsQueryType {
    const TABLE: [(Self, u16, &'static str); 16] = [
        (Self::A, 1, "A"),
        (Self::Ns, 2, "NS"),
        (Self::Cname, 5, "CNAME"),
        (Self::Soa, 6, "SOA"),
        (Self::Ptr, 12, "PTR"),
        (Self::Hinfo, 13, "HINFO"),
        (Self::Mx, 15, "MX"),
        (Self::Txt, 16, "TXT"),
        (Self::Aaaa, 28, "AAAA"),
        (Self::Srv, 33, "SRV"),
        (Self::Naptr, 35, "NAPTR"),
        (Self::Ds, 43, "DS"),
        (Self::Dnskey, 48, "DNSKEY"),
        (Self::Https, 65, "HTTPS"),
        (Self::Any, 255, "ANY"),
        (Self::Caa, 257, "CAA"),
    ];

    /// Maps an RR type code; unknown codes become [`DnsQueryType::Unknown`].
    pub fn from_code(code: u16) -> Self {
        Self::TABLE
            .iter()
            .find(|(_, c, _)| *c == code)
            .map_or(Self::Unknown(code), |(t, _, _)| *t)
    }

    /// Parses a mnemonic (`A`, `aaaa`, …, case-insensitive) or an RFC 3597
    /// `TYPE<n>`; `None` for anything else.
    pub fn from_mnemonic(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Some((t, _, _)) = Self::TABLE
            .iter()
            .find(|(_, _, m)| m.eq_ignore_ascii_case(s))
        {
            return Some(*t);
        }
        let digits = s
            .get(..4)
            .filter(|p| p.eq_ignore_ascii_case("type"))
            .and_then(|_| s.get(4..))?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<u16>().ok().map(Self::from_code)
    }

    /// The RR type code.
    pub fn code(self) -> u16 {
        match self {
            Self::Unknown(c) => c,
            known => Self::TABLE
                .iter()
                .find(|(t, _, _)| *t == known)
                .map_or(0, |(_, c, _)| *c),
        }
    }

    /// The mnemonic (`A`, `AAAA`, …), or `TYPE<n>` (RFC 3597) for unknown codes.
    pub fn mnemonic(self) -> String {
        Self::TABLE
            .iter()
            .find(|(_, c, _)| *c == self.code())
            .map_or_else(
                || format!("TYPE{}", self.code()),
                |(_, _, m)| (*m).to_owned(),
            )
    }
}

impl From<u16> for DnsQueryType {
    fn from(code: u16) -> Self {
        Self::from_code(code)
    }
}

impl From<DnsQueryType> for u16 {
    fn from(t: DnsQueryType) -> Self {
        t.code()
    }
}

impl fmt::Display for DnsQueryType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.mnemonic())
    }
}

/// DNS-specific details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsDetails {
    /// The query type.
    pub qtype: DnsQueryType,
    /// The raw query packet as received.
    #[serde(with = "b64_bytes")]
    pub raw_query: Vec<u8>,
}

/// Plain or TLS HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HttpProtocol {
    /// Cleartext HTTP.
    Http,
    /// HTTP over TLS.
    Https,
}

/// HTTP-specific details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpDetails {
    /// Cleartext or TLS.
    pub protocol: HttpProtocol,
    /// The request as received.
    #[serde(with = "b64_request")]
    pub request: HttpMessage,
    /// The response the server sent, if any.
    #[serde(with = "b64_response_opt", default)]
    pub response: Option<HttpMessage>,
}

/// Plain or TLS SMTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SmtpProtocol {
    /// Cleartext SMTP (possibly STARTTLS-upgraded).
    Smtp,
    /// Implicit-TLS SMTP.
    Smtps,
}

/// SMTP-specific details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmtpDetails {
    /// Cleartext or TLS.
    pub protocol: SmtpProtocol,
    /// The transcript of the session.
    pub conversation: String,
}

/// One recorded interaction with a payload.
///
/// Exactly one of `dns` / `http` / `smtp` is expected to be set, matching
/// `kind`; consumers must still tolerate missing details (untrusted servers).
/// Every string and byte field is server-controlled: network backends cap the
/// poll response size before decoding, and renderers sanitise control
/// characters (`custom_data`, `id`, the SMTP transcript, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interaction {
    /// Server-assigned interaction id.
    pub id: InteractionId,
    /// Protocol.
    pub kind: InteractionKind,
    /// When the server saw it.
    pub at: SystemTime,
    /// The server gave no usable time: `at` is a stand-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_server_time: bool,
    /// Source address.
    pub client_ip: IpAddr,
    /// Source port.
    pub client_port: u16,
    /// DNS details for `Dns` interactions.
    #[serde(default)]
    pub dns: Option<DnsDetails>,
    /// HTTP details for `Http` interactions.
    #[serde(default)]
    pub http: Option<HttpDetails>,
    /// SMTP details for `Smtp` interactions.
    #[serde(default)]
    pub smtp: Option<SmtpDetails>,
    /// The payload that was hit.
    pub payload_id: PayloadId,
    /// Custom data carried in the payload label, if any.
    #[serde(default)]
    pub custom_data: Option<String>,
    /// The server that recorded it.
    #[serde(default)]
    pub server: Option<ServerLocation>,
    /// The plugin whose Oracle provider reported it (PC7); `None` for the
    /// built-in backends. Shown as `◇ <plugin>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// `Vec<u8>` as a base64 string.
mod b64_bytes {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(b))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD
            .decode(s.as_bytes())
            .map_err(|e| D::Error::custom(format!("invalid base64: {e}")))
    }
}

/// A request [`HttpMessage`] as base64 of its raw bytes.
mod b64_request {
    use super::b64_bytes;
    use crate::http::HttpMessage;
    use serde::{Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(m: &HttpMessage, s: S) -> Result<S::Ok, S::Error> {
        b64_bytes::serialize(m.as_bytes(), s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<HttpMessage, D::Error> {
        b64_bytes::deserialize(d).map(HttpMessage::request)
    }
}

/// An optional response [`HttpMessage`] as base64 or `null`.
mod b64_response_opt {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::http::HttpMessage;

    pub(super) fn serialize<S: Serializer>(
        m: &Option<HttpMessage>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match m {
            Some(m) => s.serialize_some(&STANDARD.encode(m.as_bytes())),
            None => s.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<HttpMessage>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| {
                STANDARD
                    .decode(s.as_bytes())
                    .map(HttpMessage::response)
                    .map_err(|e| D::Error::custom(format!("invalid base64: {e}")))
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oast::{IdGenerator, SecretKey};
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use std::time::Duration;

    fn pid() -> PayloadId {
        IdGenerator::new(SecretKey::generate().unwrap().correlation_id())
            .unwrap()
            .next_id()
            .unwrap()
    }

    #[test]
    fn query_type_codes_round_trip() {
        for code in 0..=u16::MAX {
            assert_eq!(DnsQueryType::from_code(code).code(), code);
        }
        assert_eq!(DnsQueryType::from_code(28), DnsQueryType::Aaaa);
        assert_eq!(DnsQueryType::from_code(999), DnsQueryType::Unknown(999));
        assert_eq!(DnsQueryType::Https.to_string(), "HTTPS");
        assert_eq!(DnsQueryType::Unknown(999).to_string(), "TYPE999");
        for code in [1u16, 28, 255, 257, 999, 0, 65535] {
            let t = DnsQueryType::from_code(code);
            assert_eq!(DnsQueryType::from_mnemonic(&t.mnemonic()), Some(t));
        }
        assert_eq!(
            DnsQueryType::from_mnemonic(" aaaa "),
            Some(DnsQueryType::Aaaa)
        );
        assert_eq!(
            DnsQueryType::from_mnemonic("type28"),
            Some(DnsQueryType::Aaaa)
        );
        for bad in ["", "TYPE", "TYPE-1", "TYPE65536", "TYPE+1", "AAAAA", "é"] {
            assert_eq!(DnsQueryType::from_mnemonic(bad), None, "{bad}");
        }
        // An `Unknown` carrying a known code normalises on the way back.
        let json = serde_json::to_string(&DnsQueryType::Unknown(1)).unwrap();
        assert_eq!(json, "1");
        assert_eq!(
            serde_json::from_str::<DnsQueryType>(&json).unwrap(),
            DnsQueryType::A
        );
    }

    #[test]
    fn interaction_serde_round_trip_with_binary_bodies() {
        let mut req = b"POST /x HTTP/1.1\r\nHost: a\r\nContent-Length: 6\r\n\r\n".to_vec();
        req.extend_from_slice(&[0x00, 0xff, 0xfe, 0x80, b'\r', b'\n']);
        let mut resp = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n".to_vec();
        resp.extend_from_slice(&[0xc3, 0x28, 0x00]);
        let base = Interaction {
            no_server_time: false,
            id: InteractionId::new("int-1"),
            kind: InteractionKind::Http,
            at: SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_789),
            client_ip: "2001:db8::7".parse().unwrap(),
            client_port: 51515,
            dns: None,
            http: Some(HttpDetails {
                protocol: HttpProtocol::Https,
                request: HttpMessage::request(req.clone()),
                response: Some(HttpMessage::response(resp.clone())),
            }),
            smtp: None,
            payload_id: pid(),
            custom_data: Some("abc".into()),
            server: Some(ServerLocation::new("oast.test")),
            provider: None,
        };
        let json = serde_json::to_string(&base).unwrap();
        let back: Interaction = serde_json::from_str(&json).unwrap();
        assert_eq!(back, base);
        let http = back.http.as_ref().unwrap();
        assert_eq!(http.request.as_bytes(), req.as_slice());
        assert_eq!(http.response.as_ref().unwrap().as_bytes(), resp.as_slice());

        let dns = Interaction {
            no_server_time: false,
            kind: InteractionKind::Dns,
            http: None,
            dns: Some(DnsDetails {
                qtype: DnsQueryType::Unknown(4242),
                raw_query: vec![0, 1, 2, 0xff],
            }),
            custom_data: None,
            server: None,
            ..base.clone()
        };
        let back: Interaction =
            serde_json::from_str(&serde_json::to_string(&dns).unwrap()).unwrap();
        assert_eq!(back, dns);

        let smtp = Interaction {
            no_server_time: false,
            kind: InteractionKind::Smtp,
            http: None,
            smtp: Some(SmtpDetails {
                protocol: SmtpProtocol::Smtps,
                conversation: "EHLO x\r\n250 ok\r\n".into(),
            }),
            client_ip: "192.0.2.1".parse().unwrap(),
            ..base
        };
        let back: Interaction =
            serde_json::from_str(&serde_json::to_string(&smtp).unwrap()).unwrap();
        assert_eq!(back, smtp);
    }

    #[test]
    fn bad_persisted_data_is_an_error_not_a_panic() {
        let good = Interaction {
            no_server_time: false,
            id: InteractionId::new("i"),
            kind: InteractionKind::Dns,
            at: SystemTime::UNIX_EPOCH,
            client_ip: "127.0.0.1".parse().unwrap(),
            client_port: 1,
            dns: Some(DnsDetails {
                qtype: DnsQueryType::A,
                raw_query: vec![1],
            }),
            http: None,
            smtp: None,
            payload_id: pid(),
            custom_data: None,
            server: None,
            provider: None,
        };
        let json = serde_json::to_string(&good).unwrap();
        let bad_b64 = json.replace("\"AQ==\"", "\"!!\"");
        assert!(serde_json::from_str::<Interaction>(&bad_b64).is_err());
        let bad_id = json.replace(good.payload_id.as_str(), "short");
        assert!(serde_json::from_str::<Interaction>(&bad_id).is_err());
    }

    /// Untrusted server / project data: missing and mismatched details,
    /// overflowing timestamps, out-of-range ports, and a large body.
    #[test]
    fn untrusted_interaction_json_never_panics() {
        let pid = pid();
        let base = |extra: &str| {
            format!(
                r#"{{"id":"x","kind":"http","at":{{"secs_since_epoch":1,"nanos_since_epoch":0}},
                "client_ip":"10.0.0.1","client_port":1,"payload_id":"{pid}"{extra}}}"#
            )
        };
        // Missing details deserialize (consumers must tolerate `None`).
        let i: Interaction = serde_json::from_str(&base("")).unwrap();
        assert!(i.http.is_none() && i.dns.is_none() && i.smtp.is_none());
        // Kind says HTTP, details say DNS: accepted as data, not a panic.
        let i: Interaction =
            serde_json::from_str(&base(r#","dns":{"qtype":65535,"raw_query":""}"#)).unwrap();
        assert_eq!(i.kind, InteractionKind::Http);
        assert_eq!(i.dns.unwrap().qtype, DnsQueryType::Unknown(65535));
        // Unparseable HTTP bytes are kept raw.
        let i: Interaction =
            serde_json::from_str(&base(r#","http":{"protocol":"http","request":"AP8="}"#)).unwrap();
        assert_eq!(i.http.unwrap().request.as_bytes(), &[0x00, 0xff]);

        for bad in [
            base(r#","http":{"protocol":"gopher","request":""}"#),
            base(r#","dns":{"qtype":70000,"raw_query":""}"#),
            base(r#","dns":{"qtype":1,"raw_query":"====="}"#),
        ] {
            assert!(serde_json::from_str::<Interaction>(&bad).is_err(), "{bad}");
        }
        for at in [
            r#"{"secs_since_epoch":18446744073709551615,"nanos_since_epoch":999999999}"#,
            r#"{"secs_since_epoch":-1,"nanos_since_epoch":0}"#,
        ] {
            let json = base("").replace(r#"{"secs_since_epoch":1,"nanos_since_epoch":0}"#, at);
            assert!(serde_json::from_str::<Interaction>(&json).is_err(), "{at}");
        }
        // Out-of-range nanos carry into seconds (serde normalises), no panic.
        let json = base("").replace(
            r#"{"secs_since_epoch":1,"nanos_since_epoch":0}"#,
            r#"{"secs_since_epoch":0,"nanos_since_epoch":4294967295}"#,
        );
        let i: Interaction = serde_json::from_str(&json).unwrap();
        assert_eq!(i.at, SystemTime::UNIX_EPOCH + Duration::new(4, 294_967_295));

        let json = base("").replace(r#""client_port":1"#, r#""client_port":65536"#);
        assert!(serde_json::from_str::<Interaction>(&json).is_err());

        // A 4 MiB body decodes without blowing up (memory is ~linear in input).
        let big = STANDARD.encode(vec![b'A'; 4 << 20]);
        let i: Interaction = serde_json::from_str(&base(&format!(
            r#","http":{{"protocol":"https","request":"{big}","response":null}}"#
        )))
        .unwrap();
        assert_eq!(i.http.unwrap().request.as_bytes().len(), 4 << 20);
    }
}
