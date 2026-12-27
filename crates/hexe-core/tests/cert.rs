//! Integration tests for the local CA: persistence on disk and leaf chains
//! verified with an independent X.509 implementation (`rustls-webpki`).
#![allow(clippy::unwrap_used)] // test helpers: a failure should fail the test loudly

use std::fs;
use std::net::IpAddr;
use std::num::NonZeroUsize;
use std::sync::Arc;

use hexe_core::cert::{CertAuthority, CertError, HostError, LeafHost, CERT_FILE, KEY_FILE};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use x509_parser::extensions::GeneralName;
use x509_parser::prelude::*;

fn new_ca() -> (tempfile::TempDir, CertAuthority) {
    let dir = tempfile::tempdir().unwrap();
    let ca = CertAuthority::load_or_create(dir.path()).unwrap();
    (dir, ca)
}

/// Verify `leaf` chains to `ca` for TLS server auth and is valid for `name`.
fn verify_chain(ca: &CertAuthority, leaf: &CertificateDer<'_>, name: &str) {
    let anchor = webpki::anchor_from_trusted_cert(ca.cert_der()).unwrap();
    let ee = webpki::EndEntityCert::try_from(leaf).unwrap();
    ee.verify_for_usage(
        &[webpki::ring::ECDSA_P256_SHA256],
        &[anchor],
        &[],
        UnixTime::now(),
        webpki::KeyUsage::server_auth(),
        None,
        None,
    )
    .unwrap();
    let server_name = ServerName::try_from(name).unwrap();
    ee.verify_is_valid_for_subject_name(&server_name).unwrap();
}

#[test]
fn create_then_reload_yields_same_ca() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("config").join("ca");
    let first = CertAuthority::load_or_create(&nested).unwrap();
    let second = CertAuthority::load_or_create(&nested).unwrap();
    assert_eq!(first.cert_der(), second.cert_der());
    assert_eq!(first.fingerprint_sha256(), second.fingerprint_sha256());
    assert_eq!(first.common_name(), second.common_name());
    assert_eq!(first.cert_pem(), second.cert_pem());
    assert!(first.common_name().starts_with("HEXE CA "));

    // A leaf minted by the reloaded CA chains to the original certificate.
    let leaf = second.leaf_for("example.com").unwrap();
    verify_chain(&first, leaf.cert_der(), "example.com");
}

#[test]
fn ca_certificate_properties() {
    let (_dir, ca) = new_ca();
    let (_, x509) = parse_x509_certificate(ca.cert_der()).unwrap();
    let bc = x509.basic_constraints().unwrap().unwrap();
    assert!(bc.critical);
    assert!(bc.value.ca);
    assert_eq!(bc.value.path_len_constraint, Some(0));
    let ku = x509.key_usage().unwrap().unwrap().value;
    assert!(ku.key_cert_sign());
    assert!(ku.crl_sign());
    assert_eq!(x509.subject(), x509.issuer());

    let validity = x509.validity();
    let days = (validity.not_after.timestamp() - validity.not_before.timestamp()) / 86_400;
    assert!((3650..=3652).contains(&days), "CA validity {days} days");

    // Export formats agree.
    let from_pem = <CertificateDer<'_> as rustls_pki_types::pem::PemObject>::from_pem_slice(
        ca.cert_pem().as_bytes(),
    )
    .unwrap();
    assert_eq!(&from_pem, ca.cert_der());
    let fp = ca.fingerprint_hex();
    assert_eq!(fp.len(), 32 * 3 - 1);
    assert!(fp
        .chars()
        .all(|c| c == ':' || c.is_ascii_digit() || c.is_ascii_uppercase()));
}

#[cfg(unix)]
#[test]
fn key_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, _ca) = new_ca();
    let mode = fs::metadata(dir.path().join(KEY_FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    // No temp files left behind.
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[test]
fn leaf_chains_to_ca_with_dns_san() {
    let (_dir, ca) = new_ca();
    let leaf = ca.leaf_for("WWW.Example.org.").unwrap();
    assert_eq!(leaf.host(), &LeafHost::Dns("www.example.org".into()));
    verify_chain(&ca, leaf.cert_der(), "www.example.org");

    let (_, x509) = parse_x509_certificate(leaf.cert_der()).unwrap();
    let (_, ca_x509) = parse_x509_certificate(ca.cert_der()).unwrap();
    assert_eq!(x509.issuer(), ca_x509.subject());
    let san = x509.subject_alternative_name().unwrap().unwrap();
    assert_eq!(
        san.value.general_names,
        vec![GeneralName::DNSName("www.example.org")]
    );
    let eku = x509.extended_key_usage().unwrap().unwrap().value;
    assert!(eku.server_auth);
    assert!(!x509.is_ca());

    // Back-dated by a day, valid for about a year.
    let validity = x509.validity();
    let now = UnixTime::now().as_secs() as i64;
    let back = now - validity.not_before.timestamp();
    assert!((86_000..=86_500).contains(&back), "back-dated {back}s");
    let days = (validity.not_after.timestamp() - now) / 86_400;
    assert!((364..=365).contains(&days), "leaf validity {days} days");

    // Chain and key are usable as rustls types.
    let chain = leaf.cert_chain();
    assert_eq!(chain.len(), 2);
    assert_eq!(&chain[1], ca.cert_der());
    assert!(matches!(leaf.private_key(), PrivateKeyDer::Pkcs8(_)));
}

#[test]
fn ip_sans_for_loopback() {
    let (_dir, ca) = new_ca();
    for (input, ip) in [("127.0.0.1", "127.0.0.1"), ("::1", "::1"), ("[::1]", "::1")] {
        let leaf = ca.leaf_for(input).unwrap();
        verify_chain(&ca, leaf.cert_der(), ip);
        let (_, x509) = parse_x509_certificate(leaf.cert_der()).unwrap();
        let san = x509.subject_alternative_name().unwrap().unwrap();
        let expected: IpAddr = ip.parse().unwrap();
        let octets: Vec<u8> = match expected {
            IpAddr::V4(v4) => v4.octets().to_vec(),
            IpAddr::V6(v6) => v6.octets().to_vec(),
        };
        assert_eq!(
            san.value.general_names,
            vec![GeneralName::IPAddress(&octets)]
        );
    }
}

#[test]
fn cache_hit_returns_same_arc() {
    let (_dir, ca) = new_ca();
    let a = ca.leaf_for("example.com").unwrap();
    let b = ca.leaf_for("EXAMPLE.com.").unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    let c = ca.leaf_for("other.example.com").unwrap();
    assert!(!Arc::ptr_eq(&a, &c));
    assert_eq!(ca.cached_leaf_count(), 2);
    // `[::1]` and `::1` normalise to the same entry.
    let d = ca.leaf_for("[::1]").unwrap();
    let e = ca.leaf_for("::1").unwrap();
    assert!(Arc::ptr_eq(&d, &e));
}

#[test]
fn cache_is_bounded_lru() {
    let dir = tempfile::tempdir().unwrap();
    let ca = CertAuthority::load_or_create_with_capacity(dir.path(), NonZeroUsize::new(2).unwrap())
        .unwrap();
    let a = ca.leaf_for("a.test").unwrap();
    let _b = ca.leaf_for("b.test").unwrap();
    // Touch `a` so `b` is the least recently used.
    assert!(Arc::ptr_eq(&a, &ca.leaf_for("a.test").unwrap()));
    let _c = ca.leaf_for("c.test").unwrap();
    assert_eq!(ca.cached_leaf_count(), 2);
    assert!(Arc::ptr_eq(&a, &ca.leaf_for("a.test").unwrap()));
}

#[test]
fn concurrent_requests_share_one_leaf() {
    let (_dir, ca) = new_ca();
    let ca = Arc::new(ca);
    let leaves: Vec<_> = (0..8)
        .map(|_| {
            let ca = Arc::clone(&ca);
            std::thread::spawn(move || ca.leaf_for("race.test").unwrap())
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    // Racing minters may produce extra certs, but the cache keeps one and every
    // later lookup sees it.
    let cached = ca.leaf_for("race.test").unwrap();
    assert!(leaves.iter().any(|l| Arc::ptr_eq(l, &cached)));
    assert_eq!(ca.cached_leaf_count(), 1);
}

#[test]
fn invalid_hosts_error() {
    let (_dir, ca) = new_ca();
    for (host, check) in [
        ("", HostError::Empty),
        (".", HostError::Empty),
        ("bad host", HostError::InvalidLabel("bad host".into())),
    ] {
        match ca.leaf_for(host) {
            Err(CertError::InvalidHost(e)) => assert_eq!(e, check),
            other => panic!("{host:?}: expected InvalidHost, got {other:?}"),
        }
    }
    assert!(matches!(
        ca.leaf_for(&"a".repeat(254)),
        Err(CertError::InvalidHost(HostError::TooLong(254)))
    ));
    assert!(matches!(
        ca.leaf_for("a..b"),
        Err(CertError::InvalidHost(HostError::InvalidLabel(_)))
    ));
    assert!(matches!(
        ca.leaf_for("[::1"),
        Err(CertError::InvalidHost(HostError::InvalidIpv6(_)))
    ));
    assert_eq!(ca.cached_leaf_count(), 0);
}

#[test]
fn long_host_omits_cn_but_keeps_san() {
    let (_dir, ca) = new_ca();
    let host = format!("{}.{}.example", "a".repeat(40), "b".repeat(40));
    let leaf = ca.leaf_for(&host).unwrap();
    verify_chain(&ca, leaf.cert_der(), &host);
    let (_, x509) = parse_x509_certificate(leaf.cert_der()).unwrap();
    assert_eq!(x509.subject().iter_common_name().count(), 0);
}

#[test]
fn missing_file_is_incomplete_not_regenerated() {
    let (dir, _ca) = new_ca();
    let cert = fs::read(dir.path().join(CERT_FILE)).unwrap();
    fs::remove_file(dir.path().join(CERT_FILE)).unwrap();
    assert!(matches!(
        CertAuthority::load_or_create(dir.path()),
        Err(CertError::Incomplete { .. })
    ));
    assert!(!dir.path().join(CERT_FILE).exists());

    fs::write(dir.path().join(CERT_FILE), cert).unwrap();
    fs::remove_file(dir.path().join(KEY_FILE)).unwrap();
    assert!(matches!(
        CertAuthority::load_or_create(dir.path()),
        Err(CertError::Incomplete { .. })
    ));
    assert!(!dir.path().join(KEY_FILE).exists());
}

#[test]
fn corrupt_files_are_typed_errors() {
    let (dir, _ca) = new_ca();
    let key_path = dir.path().join(KEY_FILE);
    let cert_path = dir.path().join(CERT_FILE);
    let key = fs::read(&key_path).unwrap();
    let cert = fs::read(&cert_path).unwrap();

    fs::write(&key_path, b"not a key").unwrap();
    assert!(matches!(
        CertAuthority::load_or_create(dir.path()),
        Err(CertError::InvalidKey { .. })
    ));
    fs::write(&key_path, &key).unwrap();

    fs::write(
        &cert_path,
        b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    assert!(matches!(
        CertAuthority::load_or_create(dir.path()),
        Err(CertError::InvalidCert { .. })
    ));
    fs::write(&cert_path, b"garbage").unwrap();
    assert!(matches!(
        CertAuthority::load_or_create(dir.path()),
        Err(CertError::InvalidCert { .. })
    ));
    // Unchanged on disk: nothing was regenerated.
    assert_eq!(fs::read(&cert_path).unwrap(), b"garbage");
    fs::write(&cert_path, &cert).unwrap();
    assert!(CertAuthority::load_or_create(dir.path()).is_ok());
}

#[test]
fn mismatched_key_and_cert_error() {
    let (dir_a, _a) = new_ca();
    let (dir_b, _b) = new_ca();
    fs::copy(dir_b.path().join(KEY_FILE), dir_a.path().join(KEY_FILE)).unwrap();
    assert!(matches!(
        CertAuthority::load_or_create(dir_a.path()),
        Err(CertError::KeyMismatch)
    ));
}

#[test]
fn leaf_certificate_is_not_accepted_as_ca() {
    let (dir, ca) = new_ca();
    let leaf = ca.leaf_for("example.com").unwrap();
    let pem = ::pem::encode(&::pem::Pem::new("CERTIFICATE", leaf.cert_der().to_vec()));
    fs::write(dir.path().join(CERT_FILE), pem).unwrap();
    assert!(matches!(
        CertAuthority::load_or_create(dir.path()),
        Err(CertError::NotCa { .. })
    ));
}

/// Two processes starting at once with an empty CA dir must never end up with
/// a key from one and a certificate from the other on disk. Each racer may
/// fail (the loser sees `AlreadyExists`/`Incomplete`), but every racer that
/// succeeds must hold the CA that is persisted.
#[test]
fn concurrent_creation_never_mixes_key_and_cert() {
    for _ in 0..50 {
        let dir = tempfile::tempdir().unwrap();
        let path = Arc::new(dir.path().to_owned());
        let barrier = Arc::new(std::sync::Barrier::new(4));
        let results: Vec<_> = (0..4)
            .map(|_| {
                let path = Arc::clone(&path);
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    CertAuthority::load_or_create(&path).map(|ca| ca.fingerprint_sha256())
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        let on_disk = CertAuthority::load_or_create(&path)
            .unwrap_or_else(|e| panic!("persisted CA unusable after race: {e}"));
        for fp in results.iter().flatten() {
            assert_eq!(*fp, on_disk.fingerprint_sha256());
        }
        let stray: Vec<_> = fs::read_dir(&*path)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n != KEY_FILE && n != CERT_FILE)
            .collect();
        assert!(stray.is_empty(), "temp files left behind: {stray:?}");
    }
}

#[test]
fn leaf_aki_matches_ca_ski_after_reload() {
    let (dir, ca) = new_ca();
    let reloaded = CertAuthority::load_or_create(dir.path()).unwrap();
    let (_, ca_x509) = parse_x509_certificate(ca.cert_der()).unwrap();
    let ski = ca_x509
        .extensions()
        .iter()
        .find_map(|e| match e.parsed_extension() {
            ParsedExtension::SubjectKeyIdentifier(k) => Some(k.0.to_vec()),
            _ => None,
        })
        .expect("CA has a subject key identifier");
    for authority in [&ca, &reloaded] {
        let leaf = authority.leaf_for("aki.test").unwrap();
        let (_, x509) = parse_x509_certificate(leaf.cert_der()).unwrap();
        let aki = x509
            .extensions()
            .iter()
            .find_map(|e| match e.parsed_extension() {
                ParsedExtension::AuthorityKeyIdentifier(a) => {
                    a.key_identifier.as_ref().map(|k| k.0.to_vec())
                }
                _ => None,
            })
            .expect("leaf has an authority key identifier");
        assert_eq!(aki, ski);
        // Distinct random positive serials of at most 20 octets (RFC 5280).
        let serial = x509.raw_serial();
        assert!(serial.len() <= 20 && serial[0] & 0x80 == 0);
        assert_ne!(x509.raw_serial(), ca_x509.raw_serial());
    }
}

#[test]
fn underscore_host_gets_a_leaf() {
    let (_dir, ca) = new_ca();
    let leaf = ca.leaf_for("_dmarc.Example.com").unwrap();
    let (_, x509) = parse_x509_certificate(leaf.cert_der()).unwrap();
    let san = x509.subject_alternative_name().unwrap().unwrap();
    assert_eq!(
        san.value.general_names,
        vec![GeneralName::DNSName("_dmarc.example.com")]
    );
}

/// An expired CA (e.g. a ten-year-old install) loads, but refuses to mint
/// leaves with a typed error instead of producing notAfter < notBefore.
#[test]
fn expired_ca_refuses_to_mint() {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, KeyUsagePurpose};
    let dir = tempfile::tempdir().unwrap();
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    params.not_before = rcgen::date_time_ymd(2010, 1, 1);
    params.not_after = rcgen::date_time_ymd(2020, 1, 1);
    let cert = params.self_signed(&key).unwrap();
    fs::write(dir.path().join(KEY_FILE), key.serialize_pem()).unwrap();
    fs::write(dir.path().join(CERT_FILE), cert.pem()).unwrap();

    let ca = CertAuthority::load_or_create(dir.path()).unwrap();
    assert!(matches!(
        ca.leaf_for("example.com"),
        Err(CertError::CaExpired { .. })
    ));
    assert_eq!(ca.cached_leaf_count(), 0);
}

/// Full TLS handshake with `tokio-rustls` (ring provider): the server presents
/// `leaf_for(host)`'s chain and key, the client trusts only the CA. Proves the
/// material is directly usable by the MITM proxy (B2/B3).
async fn handshake(ca: &CertAuthority, host: &str, sni: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::rustls::{self, pki_types::ServerName as RServerName};

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let leaf = ca.leaf_for(host).unwrap();
    let server_cfg = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(leaf.cert_chain(), leaf.private_key())
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.cert_der().clone()).unwrap();
    let client_cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();

    let (client_io, server_io) = tokio::io::duplex(16 * 1024);
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_cfg));
    let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));
    let server = tokio::spawn(async move {
        let mut tls = acceptor.accept(server_io).await.unwrap();
        let mut buf = [0u8; 4];
        tls.read_exact(&mut buf).await.unwrap();
        tls.write_all(b"pong").await.unwrap();
        tls.shutdown().await.unwrap();
        buf
    });
    let name = RServerName::try_from(sni.to_owned()).unwrap();
    let mut tls = connector
        .connect(name, client_io)
        .await
        .unwrap_or_else(|e| panic!("handshake for {host:?} failed: {e}"));
    tls.write_all(b"ping").await.unwrap();
    let mut reply = Vec::new();
    tls.read_to_end(&mut reply).await.unwrap();
    assert_eq!(reply, b"pong");
    assert_eq!(&server.await.unwrap(), b"ping");
}

#[tokio::test]
async fn tls_handshake_with_rustls_succeeds() {
    let (dir, ca) = new_ca();
    handshake(&ca, "Example.COM.", "example.com").await;
    handshake(&ca, "127.0.0.1", "127.0.0.1").await;
    handshake(&ca, "[::1]", "::1").await;
    // A CA reloaded from disk signs leaves the original trust anchor accepts.
    let reloaded = CertAuthority::load_or_create(dir.path()).unwrap();
    handshake(&reloaded, "reloaded.test", "reloaded.test").await;
}

#[tokio::test]
async fn tls_handshake_rejects_wrong_name() {
    use tokio_rustls::rustls::{self, pki_types::ServerName as RServerName};
    let (_dir, ca) = new_ca();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let leaf = ca.leaf_for("a.test").unwrap();
    let server_cfg = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(leaf.cert_chain(), leaf.private_key())
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.cert_der().clone()).unwrap();
    let client_cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let (client_io, server_io) = tokio::io::duplex(16 * 1024);
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_cfg));
    let server = tokio::spawn(async move { acceptor.accept(server_io).await.is_err() });
    let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));
    let res = connector
        .connect(RServerName::try_from("b.test").unwrap(), client_io)
        .await;
    assert!(res.is_err(), "client must reject a leaf for another host");
    assert!(server.await.unwrap());
}

/// QA-PX-12: a key others can read (a restored backup) is closed on load.
#[cfg(unix)]
#[test]
fn a_readable_ca_key_is_tightened_on_load() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, ca) = new_ca();
    let key = dir.path().join(KEY_FILE);
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    let again = CertAuthority::load_or_create(dir.path()).unwrap();
    assert_eq!(again.fingerprint_sha256(), ca.fingerprint_sha256());
    let mode = fs::metadata(&key).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}
