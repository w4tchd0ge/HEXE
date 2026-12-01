//! Upstream TLS failures in plain words (playtest QA-2356): what went wrong
//! with the server's certificate or handshake, said the way a tester would
//! say it, with the library's own text kept (bounded) on a second line and,
//! for a certificate the client refused, where the setting is that lets
//! such a server through.

use std::io;

/// Longest raw library text kept after the plain sentence.
pub const RAW_MAX: usize = 200;

/// The Settings route that relaxes verification (named, never applied).
pub const RELAX_HINT: &str =
    "to test it anyway: Settings › Proxy › Verify upstream TLS (off for every host; restart to apply)";

/// What kind of failure it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsFailure {
    /// The certificate is signed by itself.
    SelfSigned,
    /// The certificate is a CA certificate presented as the server's own.
    CaAsServer,
    /// The certificate has expired.
    Expired,
    /// The certificate is not valid yet.
    NotYetValid,
    /// The certificate names another host.
    WrongName,
    /// The certificate's issuer is not trusted.
    UnknownIssuer,
    /// The certificate was revoked.
    Revoked,
    /// Another certificate problem.
    BadCertificate,
    /// The server did not answer with TLS at all (plain HTTP on the port?).
    NotTls,
    /// No common protocol version or cipher.
    Incompatible,
    /// Anything else.
    Other,
}

impl TlsFailure {
    /// Whether the client refused the server's certificate (so turning
    /// verification off would let it through).
    pub const fn is_certificate(self) -> bool {
        !matches!(self, Self::NotTls | Self::Incompatible | Self::Other)
    }

    /// The plain sentence.
    pub const fn words(self) -> &'static str {
        match self {
            Self::SelfSigned => "the server's certificate is self-signed",
            Self::CaAsServer => {
                "the server presents a CA certificate as its own (typical of `openssl req -x509` test certificates)"
            }
            Self::Expired => "the server's certificate has expired",
            Self::NotYetValid => "the server's certificate is not valid yet (check the clock)",
            Self::WrongName => "the server's certificate is for another name",
            Self::UnknownIssuer => "the server's certificate is signed by an issuer HEXE does not trust",
            Self::Revoked => "the server's certificate was revoked",
            Self::BadCertificate => "the server's certificate could not be verified",
            Self::NotTls => "the server did not answer with TLS (is that a plain-HTTP port?)",
            Self::Incompatible => {
                "the server and HEXE share no TLS version or cipher (protocol or cipher mismatch)"
            }
            Self::Other => "the TLS handshake failed",
        }
    }
}

/// Classifies a handshake error (`tokio-rustls` wraps the `rustls` error in
/// the `io::Error`); a text match is the fallback for errors that only show
/// their kind in their debug form (`OtherError(CaUsedAsEndEntity)`).
pub fn classify(e: &io::Error) -> TlsFailure {
    use rustls::{CertificateError as C, Error as R};
    if let Some(r) = e.get_ref().and_then(|x| x.downcast_ref::<R>()) {
        return match r {
            R::InvalidCertificate(c) => match c {
                C::Expired | C::ExpiredContext { .. } => TlsFailure::Expired,
                C::NotValidYet | C::NotValidYetContext { .. } => TlsFailure::NotYetValid,
                C::NotValidForName | C::NotValidForNameContext { .. } => TlsFailure::WrongName,
                C::UnknownIssuer => TlsFailure::UnknownIssuer,
                C::Revoked => TlsFailure::Revoked,
                other => from_text(&format!("{other:?}")).unwrap_or(TlsFailure::BadCertificate),
            },
            R::InvalidMessage(_) => TlsFailure::NotTls,
            R::PeerIncompatible(_) => TlsFailure::Incompatible,
            R::AlertReceived(a) => match a {
                rustls::AlertDescription::HandshakeFailure
                | rustls::AlertDescription::ProtocolVersion
                | rustls::AlertDescription::InsufficientSecurity => TlsFailure::Incompatible,
                _ => TlsFailure::Other,
            },
            other => from_text(&format!("{other:?}")).unwrap_or(TlsFailure::Other),
        };
    }
    from_text(&e.to_string()).unwrap_or(TlsFailure::Other)
}

fn from_text(t: &str) -> Option<TlsFailure> {
    let pairs = [
        ("CaUsedAsEndEntity", TlsFailure::CaAsServer),
        ("SelfSigned", TlsFailure::SelfSigned),
        ("Expired", TlsFailure::Expired),
        ("expired", TlsFailure::Expired),
        ("NotValidYet", TlsFailure::NotYetValid),
        ("NotValidForName", TlsFailure::WrongName),
        ("UnknownIssuer", TlsFailure::UnknownIssuer),
        ("InvalidContentType", TlsFailure::NotTls),
        ("corrupt message", TlsFailure::NotTls),
        ("PeerIncompatible", TlsFailure::Incompatible),
        ("HandshakeFailure", TlsFailure::Incompatible),
        ("ProtocolVersion", TlsFailure::Incompatible),
    ];
    pairs
        .iter()
        .find(|(needle, _)| t.contains(needle))
        .map(|(_, k)| *k)
}

/// The error's whole text: the plain sentence (and the relax hint for a
/// refused certificate) on the first line, the library's text bounded to
/// [`RAW_MAX`] characters on the second.
pub fn describe(host: &str, e: &io::Error) -> String {
    let kind = classify(e);
    let raw: String = e.to_string().chars().take(RAW_MAX).collect();
    let cut = if e.to_string().chars().count() > RAW_MAX {
        "…"
    } else {
        ""
    };
    let hint = if kind.is_certificate() {
        format!(" · {RELAX_HINT}")
    } else {
        String::new()
    };
    format!(
        "TLS handshake with {host} failed: {}{hint}\n  details: {raw}{cut}",
        kind.words()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{CertificateError as C, Error as R};

    fn io(e: R) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, e)
    }

    #[test]
    fn each_case_has_plain_words_and_the_raw_text_second() {
        for (e, kind) in [
            (R::InvalidCertificate(C::Expired), TlsFailure::Expired),
            (
                R::InvalidCertificate(C::UnknownIssuer),
                TlsFailure::UnknownIssuer,
            ),
            (
                R::InvalidCertificate(C::NotValidForName),
                TlsFailure::WrongName,
            ),
            (
                R::InvalidCertificate(C::NotValidYet),
                TlsFailure::NotYetValid,
            ),
            (
                R::InvalidMessage(rustls::InvalidMessage::InvalidContentType),
                TlsFailure::NotTls,
            ),
            (
                R::PeerIncompatible(rustls::PeerIncompatible::NoCipherSuitesInCommon),
                TlsFailure::Incompatible,
            ),
            (
                R::AlertReceived(rustls::AlertDescription::HandshakeFailure),
                TlsFailure::Incompatible,
            ),
        ] {
            let err = io(e);
            assert_eq!(classify(&err), kind, "{err}");
            let text = describe("localhost", &err);
            let mut lines = text.lines();
            let first = lines.next().unwrap_or_default();
            assert!(first.contains(kind.words()), "{text}");
            assert_eq!(first.contains("Settings › Proxy"), kind.is_certificate());
            assert!(lines.next().is_some_and(|l| l.starts_with("  details: ")));
        }
    }

    #[test]
    fn a_ca_used_as_a_server_certificate_is_named() {
        // What the playtest saw: `Other(OtherError(CaUsedAsEndEntity))`.
        let err =
            io::Error::other("invalid peer certificate: Other(OtherError(CaUsedAsEndEntity))");
        assert_eq!(classify(&err), TlsFailure::CaAsServer);
        let text = describe("localhost", &err);
        assert!(text.starts_with("TLS handshake with localhost failed: the server presents a CA"));
        assert!(!text
            .lines()
            .next()
            .unwrap_or_default()
            .contains("OtherError"));
    }

    #[test]
    fn the_raw_text_is_bounded() {
        let err = io::Error::other("x".repeat(5000));
        let text = describe("h", &err);
        assert!(text.len() < 600, "{}", text.len());
        assert!(text.ends_with('…'));
    }
}
