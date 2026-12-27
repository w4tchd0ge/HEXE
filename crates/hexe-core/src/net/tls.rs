//! rustls configuration for both sides of the proxy, on the `ring` provider.
//!
//! Everything is built with an explicit [`CryptoProvider`] (`ring`, matching
//! the CA in [`crate::cert`]) rather than a process-wide default, so the
//! crate never needs `aws-lc-rs` and never races other code over
//! `CryptoProvider::install_default`.
//!
//! # Upstream trust roots
//!
//! Verification uses the Mozilla root set compiled in via `webpki-roots`,
//! plus any caller-supplied extra roots ([`UpstreamTls::Verify`]). We chose
//! that over `rustls-native-certs` because it behaves identically on every
//! platform, needs no file-system or keychain access at start-up (which can
//! fail or block), and keeps verification deterministic in tests. Users behind
//! a corporate TLS-inspecting gateway add its root as an extra root.
//! [`UpstreamTls::InsecureNoVerify`] disables verification for test targets.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

use crate::cert::LeafCert;

/// ALPN identifier for HTTP/2.
pub const ALPN_H2: &[u8] = b"h2";
/// ALPN identifier for HTTP/1.1.
pub const ALPN_HTTP11: &[u8] = b"http/1.1";

/// The crypto provider used for every TLS config in hexe.
pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// How upstream server certificates are checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamTls {
    /// Verify against the bundled Mozilla roots plus `extra_roots` (DER).
    Verify {
        /// Additional trust anchors (e.g. a corporate or test CA).
        extra_roots: Vec<CertificateDer<'static>>,
    },
    /// Accept any certificate. For deliberately broken test targets only:
    /// the connection is encrypted but **not authenticated**.
    InsecureNoVerify,
}

/// Verifying, on purpose: this is the default of every client HEXE builds
/// for its own connections (Oracle servers, the Apprentice's model, a plain
/// `ClientConfig::default()`). The proxy's `[proxy] upstream_tls_verify`
/// default is **off** (playtest B1) and is decided by the TUI's config, which
/// names the variant it wants and never relies on this default.
impl Default for UpstreamTls {
    fn default() -> Self {
        Self::Verify {
            extra_roots: Vec::new(),
        }
    }
}

/// Errors building a TLS configuration.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TlsConfigError {
    /// rustls rejected the configuration (bad key, unsupported versions…).
    #[error("tls configuration: {0}")]
    Rustls(#[from] rustls::Error),
}

/// Builds an upstream client config. `alpn` lists protocols to offer, in
/// preference order (empty: no ALPN extension).
pub fn client_config(
    tls: &UpstreamTls,
    alpn: &[&[u8]],
) -> Result<rustls::ClientConfig, TlsConfigError> {
    let provider = provider();
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?;
    let mut config = match tls {
        UpstreamTls::Verify { extra_roots } => {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            for root in extra_roots {
                roots.add(root.clone())?;
            }
            builder.with_root_certificates(roots).with_no_client_auth()
        }
        UpstreamTls::InsecureNoVerify => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(InsecureNoVerify(provider)))
            .with_no_client_auth(),
    };
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Ok(config)
}

/// Builds the MITM server config presenting `leaf` to the client.
pub fn server_config(
    leaf: &LeafCert,
    alpn: &[&[u8]],
) -> Result<rustls::ServerConfig, TlsConfigError> {
    let mut config = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(leaf.cert_chain(), leaf.private_key())?;
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Ok(config)
}

/// Accepts every server certificate; handshake signatures are still checked
/// so the TLS session itself is well-formed.
#[derive(Debug)]
struct InsecureNoVerify(Arc<CryptoProvider>);

impl ServerCertVerifier for InsecureNoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Says what is wrong with a certificate [`UpstreamTls::InsecureNoVerify`]
/// let through: the normal check, whose verdict is only noted.
#[derive(Debug, Clone)]
pub(crate) struct CertCheck(Arc<WebPkiServerVerifier>);

impl CertCheck {
    /// The check against the bundled roots; `None` for a config that
    /// verifies (a bad certificate never gets as far as being noted).
    pub(crate) fn new(tls: &UpstreamTls) -> Option<Self> {
        if *tls != UpstreamTls::InsecureNoVerify {
            return None;
        }
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
            .build()
            .map_err(|error| tracing::warn!(%error, "server certificates will not be checked"))
            .ok()
            .map(Self)
    }

    /// Why the server's certificate would have been refused, if it would.
    /// Reads the chain off the connection, so a resumed session counts too.
    pub(crate) fn complaint(
        &self,
        state: &rustls::CommonState,
        name: &ServerName<'_>,
    ) -> Option<&'static str> {
        let (leaf, chain) = state.peer_certificates()?.split_first()?;
        let error = self
            .0
            .verify_server_cert(leaf, chain, name, &[], UnixTime::now())
            .err()?;
        let error = std::io::Error::new(std::io::ErrorKind::InvalidData, error);
        Some(super::tls_words::classify(&error).label())
    }
}

/// What was negotiated on a TLS connection.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TlsInfo {
    /// SNI sent (client side) or received (server side), if any.
    pub sni: Option<String>,
    /// Negotiated ALPN protocol, if any (lossy UTF-8).
    pub alpn: Option<String>,
    /// Protocol version, e.g. `TLSv1_3`.
    pub version: Option<String>,
    /// Cipher suite name.
    pub cipher: Option<String>,
    /// Why the server's certificate would not have passed verification,
    /// when it was accepted because verification is off (a few words, e.g.
    /// `expired certificate`).
    pub cert_error: Option<&'static str>,
}

impl TlsInfo {
    /// Captures the negotiated parameters of a rustls connection.
    pub fn from_common(state: &rustls::CommonState, sni: Option<String>) -> Self {
        Self {
            sni,
            alpn: state
                .alpn_protocol()
                .map(|p| String::from_utf8_lossy(p).into_owned()),
            version: state.protocol_version().map(|v| format!("{v:?}")),
            cipher: state
                .negotiated_cipher_suite()
                .map(|c| format!("{:?}", c.suite())),
            cert_error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn configs_build_on_ring() {
        let c = client_config(&UpstreamTls::default(), &[ALPN_H2, ALPN_HTTP11]).unwrap();
        assert_eq!(c.alpn_protocols, vec![b"h2".to_vec(), b"http/1.1".to_vec()]);
        client_config(&UpstreamTls::InsecureNoVerify, &[]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let ca = crate::cert::CertAuthority::load_or_create(dir.path()).unwrap();
        let leaf = ca.leaf_for("example.com").unwrap();
        server_config(&leaf, &[ALPN_HTTP11]).unwrap();
    }

    #[test]
    fn bad_extra_root_is_an_error() {
        let tls = UpstreamTls::Verify {
            extra_roots: vec![CertificateDer::from(vec![1, 2, 3])],
        };
        assert!(client_config(&tls, &[]).is_err());
    }
}
