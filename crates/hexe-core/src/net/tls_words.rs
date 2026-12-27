//! Upstream TLS failures in plain words (playtest QA-2356, D1): what went
//! wrong with the server's certificate or handshake, said the way a tester
//! would say it, in three parts that never run together — the cause, what
//! the user can do about it (for a certificate the client refused: where
//! the setting is that lets such a server through), and the library's own
//! text, bounded. [`TlsReport`] carries the parts (the proxy's error page
//! lays them out); [`describe`] is the same three as text lines.
//!
//! **Old servers (playtest D3).** HEXE's TLS library speaks TLS 1.2 and
//! TLS 1.3 with modern cipher suites only, so three failures that used to
//! share one sentence are told apart, by the library's error value and the
//! server's alert, never by matching words in a message:
//!
//! | Class | From |
//! |---|---|
//! | [`TlsFailure::OldProtocol`] | `PeerIncompatible::ServerDoesNotSupportTls12Or13` (the server answered with an older version), alert `protocol_version` (it refused ours) |
//! | [`TlsFailure::NoSharedCipher`] | `PeerIncompatible::NoCipherSuitesInCommon`, alert `insufficient_security` |
//! | [`TlsFailure::Incompatible`] | alert `handshake_failure` (no reason given: a version, a cipher, a curve, a client certificate…), every other `PeerIncompatible` |
//!
//! None of them is a certificate problem, and each says so: turning
//! verification off does not help, and HEXE has no setting that does.

use std::io;

/// Longest raw library text kept after the plain sentence.
pub const RAW_MAX: usize = 200;

/// The setting that relaxes verification, as Settings shows it (named,
/// never applied).
pub const RELAX_PATH: &str = "Settings › Proxy › Verify upstream TLS";

/// The Settings section that setting is in, for a sentence that has
/// already named the setting.
pub const RELAX_SECTION: &str = "Settings › Proxy";

/// The setting's own name, as Settings shows it.
pub const RELAX_NAME: &str = "Verify upstream TLS";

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
    /// The server only offers a TLS/SSL version older than TLS 1.2, which
    /// HEXE cannot speak.
    OldProtocol,
    /// The server and HEXE have no cipher suite in common.
    NoSharedCipher,
    /// The server and HEXE could not agree on the handshake's parameters
    /// and nothing says which (the catch-all of this family).
    Incompatible,
    /// Anything else.
    Other,
}

impl TlsFailure {
    /// Whether the client refused the server's certificate (so turning
    /// verification off would let it through).
    pub const fn is_certificate(self) -> bool {
        !matches!(
            self,
            Self::NotTls
                | Self::OldProtocol
                | Self::NoSharedCipher
                | Self::Incompatible
                | Self::Other
        )
    }

    /// A few words, for a certificate that was accepted all the same.
    pub const fn label(self) -> &'static str {
        match self {
            Self::SelfSigned => "self-signed certificate",
            Self::CaAsServer => "CA certificate used as the server's",
            Self::Expired => "expired certificate",
            Self::NotYetValid => "certificate not valid yet",
            Self::WrongName => "certificate for another name",
            Self::UnknownIssuer => "certificate from an unknown issuer",
            Self::Revoked => "revoked certificate",
            _ => "certificate not verifiable",
        }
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
            Self::OldProtocol => {
                "the server only offers a TLS/SSL version older than TLS 1.2, which HEXE cannot speak"
            }
            Self::NoSharedCipher => "the server and HEXE have no cipher suite in common",
            Self::Incompatible => {
                "the server and HEXE could not agree on TLS settings (often an old protocol version or no shared cipher suite)"
            }
            Self::Other => "the TLS handshake failed",
        }
    }

    /// What the user can do, one list entry each. An entry that names the
    /// setting spells it as [`RELAX_PATH`], or names it ([`RELAX_NAME`])
    /// and then where it is ([`RELAX_SECTION`]). The certificate entry
    /// says the setting is on before it says to turn it off: HEXE ships
    /// with it off, so "off is the default" beside "turn it off" read as
    /// a contradiction (playtest D1 review).
    pub const fn advice(self) -> &'static [&'static str] {
        match self {
            Self::NotTls => &[
                "Check the scheme and the port: this looks like a port that speaks plain HTTP, so try http:// instead of https://.",
            ],
            Self::OldProtocol => &[
                "HEXE cannot connect to servers limited to TLS 1.0, TLS 1.1 or SSLv3 today: it speaks TLS 1.2 and TLS 1.3 only, and has no setting that adds the old versions.",
                "Changing Settings › Proxy › Verify upstream TLS does not help: that setting is about certificates, not protocol versions.",
            ],
            Self::NoSharedCipher => &[
                "HEXE offers modern cipher suites only (TLS 1.3, and TLS 1.2 with ECDHE key exchange and AES-GCM or ChaCha20-Poly1305) and has no setting that adds older ones, so it cannot connect to this server today.",
                "Changing Settings › Proxy › Verify upstream TLS does not help: that setting is about certificates, not cipher suites.",
            ],
            Self::Incompatible => &[
                "HEXE speaks TLS 1.2 and TLS 1.3 with modern cipher suites only; it cannot connect to a server limited to TLS 1.0, TLS 1.1, SSLv3 or older cipher suites today, and has no setting that changes this.",
                "Changing Settings › Proxy › Verify upstream TLS does not help: that setting is about certificates.",
            ],
            Self::Other => &[
                "Try again; if it keeps failing, the technical details say what the TLS library saw.",
            ],
            _ => &[
                "Verify upstream TLS is on in this project. To test this host anyway, turn it off in Settings › Proxy (HEXE ships with it off).",
                "The setting applies after HEXE restarts, and to every host, not only this one.",
            ],
        }
    }
}

/// One failed handshake, in parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsReport {
    /// The server name.
    pub host: String,
    /// What kind of failure.
    pub kind: TlsFailure,
    /// The library's text, at most [`RAW_MAX`] characters (`…` when cut).
    pub raw: String,
}

impl TlsReport {
    /// The report as text: the plain sentence on the first line, what the
    /// user can do on the second, the library's text on the third.
    pub fn text(&self) -> String {
        format!(
            "TLS handshake with {} failed: {}\n  what you can do: {}\n  details: {}",
            self.host,
            self.kind.words(),
            self.kind.advice().join(" "),
            self.raw
        )
    }
}

/// Reads a handshake error with `host` into its parts.
pub fn report(host: &str, e: &io::Error) -> TlsReport {
    let text = e.to_string();
    let mut raw: String = text.chars().take(RAW_MAX).collect();
    if text.chars().count() > RAW_MAX {
        raw.push('…');
    }
    TlsReport {
        host: host.to_owned(),
        kind: classify(e),
        raw,
    }
}

/// Classifies a handshake error (`tokio-rustls` wraps the `rustls` error in
/// the `io::Error`); a text match is the fallback for errors that only show
/// their kind in their debug form (`OtherError(CaUsedAsEndEntity)`).
pub fn classify(e: &io::Error) -> TlsFailure {
    use rustls::{AlertDescription as A, CertificateError as C, Error as R, PeerIncompatible as P};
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
            // The server answered with a version below TLS 1.2.
            R::PeerIncompatible(P::ServerDoesNotSupportTls12Or13) => TlsFailure::OldProtocol,
            R::PeerIncompatible(P::NoCipherSuitesInCommon) => TlsFailure::NoSharedCipher,
            R::PeerIncompatible(_) => TlsFailure::Incompatible,
            R::AlertReceived(a) => match a {
                // RFC 8446 §6.2: the version the client offered is
                // recognised but not supported (an old server refusing
                // TLS 1.2+).
                A::ProtocolVersion => TlsFailure::OldProtocol,
                // "the server requires parameters more secure than those
                // supported by the client": a cipher-suite mismatch.
                A::InsufficientSecurity => TlsFailure::NoSharedCipher,
                // "unable to negotiate an acceptable set of security
                // parameters": version, cipher, curve… the alert does not
                // say, so neither does HEXE.
                A::HandshakeFailure => TlsFailure::Incompatible,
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
        // The library's own names for its values, as its text shows them
        // (`peer is incompatible: NoCipherSuitesInCommon`, `received fatal
        // alert: ProtocolVersion`): the same split as above.
        ("ServerDoesNotSupportTls12Or13", TlsFailure::OldProtocol),
        ("NoCipherSuitesInCommon", TlsFailure::NoSharedCipher),
        ("PeerIncompatible", TlsFailure::Incompatible),
        ("peer is incompatible", TlsFailure::Incompatible),
        ("alert: ProtocolVersion", TlsFailure::OldProtocol),
        ("alert: InsufficientSecurity", TlsFailure::NoSharedCipher),
        ("alert: HandshakeFailure", TlsFailure::Incompatible),
    ];
    pairs
        .iter()
        .find(|(needle, _)| t.contains(needle))
        .map(|(_, k)| *k)
}

/// The error's whole text ([`TlsReport::text`]): the plain sentence, what
/// the user can do, and the library's text bounded to [`RAW_MAX`]
/// characters, each on its own line.
pub fn describe(host: &str, e: &io::Error) -> String {
    report(host, e).text()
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
                TlsFailure::NoSharedCipher,
            ),
            (
                R::PeerIncompatible(rustls::PeerIncompatible::ServerDoesNotSupportTls12Or13),
                TlsFailure::OldProtocol,
            ),
            (
                R::AlertReceived(rustls::AlertDescription::HandshakeFailure),
                TlsFailure::Incompatible,
            ),
        ] {
            let err = io(e);
            assert_eq!(classify(&err), kind, "{err}");
            let text = describe("localhost", &err);
            // Three parts, three lines (playtest D1): never one run-on.
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 3, "{text}");
            assert_eq!(
                lines[0],
                format!("TLS handshake with localhost failed: {}", kind.words())
            );
            assert!(lines[1].starts_with("  what you can do: "), "{text}");
            // Only a refused certificate is told to turn verification off.
            assert_eq!(
                lines[1].contains(&format!(
                    "{RELAX_NAME} is on in this project. To test this host anyway, turn it \
                     off in {RELAX_SECTION} (HEXE ships with it off)."
                )),
                kind.is_certificate(),
                "{text}"
            );
            // Never "turn off … (off is the default)" again.
            assert!(!lines[1].contains("off is the default"), "{text}");
            assert_eq!(
                lines[1].contains("after HEXE restarts, and to every host"),
                kind.is_certificate()
            );
            assert_eq!(lines[2], format!("  details: {err}"));
            let parts = report("localhost", &err);
            assert_eq!((parts.kind, parts.raw), (kind, err.to_string()));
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
        assert!(
            text.contains(RELAX_NAME) && text.contains(RELAX_SECTION),
            "{text}"
        );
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
        assert!(text.len() < 700, "{}", text.len());
        assert!(text.ends_with('…'));
        assert_eq!(report("h", &err).raw.chars().count(), RAW_MAX + 1);
    }

    // ---- playtest D3: old protocol, no shared cipher, the rest ------------

    use rustls::{AlertDescription as A, PeerIncompatible as P};

    #[test]
    fn an_old_protocol_a_cipher_mismatch_and_the_rest_are_told_apart() {
        for (e, kind) in [
            // The server answered with TLS 1.1 or older…
            (
                R::PeerIncompatible(P::ServerDoesNotSupportTls12Or13),
                TlsFailure::OldProtocol,
            ),
            // … or refused the versions HEXE offered.
            (
                R::AlertReceived(A::ProtocolVersion),
                TlsFailure::OldProtocol,
            ),
            (
                R::PeerIncompatible(P::NoCipherSuitesInCommon),
                TlsFailure::NoSharedCipher,
            ),
            (
                R::AlertReceived(A::InsufficientSecurity),
                TlsFailure::NoSharedCipher,
            ),
            // No reason given: not called either of the two.
            (
                R::AlertReceived(A::HandshakeFailure),
                TlsFailure::Incompatible,
            ),
            (
                R::PeerIncompatible(P::NoKxGroupsInCommon),
                TlsFailure::Incompatible,
            ),
            (
                R::PeerIncompatible(P::ServerTlsVersionIsDisabledByOurConfig),
                TlsFailure::Incompatible,
            ),
            (
                R::PeerIncompatible(P::ExtendedMasterSecretExtensionRequired),
                TlsFailure::Incompatible,
            ),
            // Other alerts stay out of the family.
            (R::AlertReceived(A::InternalError), TlsFailure::Other),
            (R::AlertReceived(A::UnrecognisedName), TlsFailure::Other),
        ] {
            let err = io(e);
            assert_eq!(classify(&err), kind, "{err}");
            // The same class from the text alone (an error that reached us
            // without its value).
            if kind != TlsFailure::Other {
                assert_eq!(classify(&io::Error::other(err.to_string())), kind, "{err}");
            }
        }
    }

    #[test]
    fn an_old_only_server_is_named_plainly_and_no_setting_is_promised() {
        let old = [
            io(R::PeerIncompatible(P::ServerDoesNotSupportTls12Or13)),
            io(R::AlertReceived(A::ProtocolVersion)),
        ];
        for err in &old {
            let text = describe("legacy.test", err);
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(
                lines[0],
                "TLS handshake with legacy.test failed: the server only offers a TLS/SSL \
                 version older than TLS 1.2, which HEXE cannot speak"
            );
            assert!(
                lines[1].contains(
                    "HEXE cannot connect to servers limited to TLS 1.0, TLS 1.1 or SSLv3 today"
                ),
                "{text}"
            );
        }
        for kind in [
            TlsFailure::OldProtocol,
            TlsFailure::NoSharedCipher,
            TlsFailure::Incompatible,
        ] {
            assert!(!kind.is_certificate());
            let advice = kind.advice().join(" ");
            // The one setting a user would reach for is ruled out by name…
            assert!(
                advice.contains(&format!("Changing {RELAX_PATH} does not help")),
                "{advice}"
            );
            // … and nothing is offered in its place.
            assert!(advice.contains("has no setting"), "{advice}");
            assert!(advice.contains("today"), "{advice}");
            for promise in ["turn off", "turn on", "enable", "set "] {
                assert!(!advice.contains(promise), "{promise}: {advice}");
            }
        }
        assert!(TlsFailure::NoSharedCipher
            .words()
            .contains("no cipher suite in common"));
        assert_ne!(
            TlsFailure::OldProtocol.words(),
            TlsFailure::Incompatible.words()
        );
    }
}
