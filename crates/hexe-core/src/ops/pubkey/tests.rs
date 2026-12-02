//! Tests of the public-key group.
//!
//! Known answers come from outside: the RFC 8410 §10.2 example certificate
//! (its ASN.1 dump in the RFC gives every field), cross-checked with OpenSSL
//! 3 (`openssl x509 -text -fingerprint`, `openssl asn1parse`); CyberChef's
//! own test certificate and PEM pairs, quoted as data in
//! `testdata/cyberchef/pubkey.toml`; and certificates generated at test time
//! with `rcgen` (no key is committed).

use proptest::prelude::*;
use serde_json::{json, Value};

use crate::ops::{lookup, ArgsError, OpError, OpRegistry, Operation};
use crate::recipe::{op_from_toml_table, Profile, Recipe, RunLimits, RunStatus};

use super::common::MAX_INPUT;

// ---- fixtures and helpers ---------------------------------------------------

/// RFC 8410 §10.2: "An example of a self-issued PKIX certificate using
/// Ed25519 to sign an X25519 public key" (public data, no private key).
const RFC8410_CERT: &str = "-----BEGIN CERTIFICATE-----
MIIBLDCB36ADAgECAghWAUdKKo3DMDAFBgMrZXAwGTEXMBUGA1UEAwwOSUVURiBUZX
N0IERlbW8wHhcNMTYwODAxMTIxOTI0WhcNNDAxMjMxMjM1OTU5WjAZMRcwFQYDVQQD
DA5JRVRGIFRlc3QgRGVtbzAqMAUGAytlbgMhAIUg8AmJMKdUdIt93LQ+91oNvzoNJj
ga9OukqY6qm05qo0UwQzAPBgNVHRMBAf8EBTADAQEAMA4GA1UdDwEBAAQEAwIDCDAg
BgNVHQ4BAQAEFgQUmx9e7e0EM4Xk97xiPFl1uQvIuzswBQYDK2VwA0EAryMB/t3J5v
/BzKc9dNZIpDmAgs3babFOTQbs+BolzlDUwsPrdGxO3YNGhW7Ibz3OGhhlxXrCe1Cg
w1AH9efZBw==
-----END CERTIFICATE-----
";

/// RFC 8410 §4 / §10.1: the example Ed25519 public key (SubjectPublicKeyInfo).
const RFC8410_SPKI: &str = "-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAGb9ECWmEzf6FQbrBZ9w7lshQhqowtrbLDFw4rXAxZuE=
-----END PUBLIC KEY-----";

/// The data file of CyberChef's pairs.
fn cyberchef_cases() -> Vec<toml::Value> {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/pubkey.toml")).expect("valid TOML");
    data["case"].as_array().expect("cases").clone()
}

/// The input of the CyberChef case `name`.
fn cyberchef_input(name: &str) -> String {
    cyberchef_cases()
        .iter()
        .find(|c| c["name"].as_str() == Some(name))
        .and_then(|c| c["input"].as_str())
        .unwrap_or_else(|| panic!("no case {name}"))
        .to_owned()
}

fn built(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).expect("registered").build)(&args).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(id: &str, args: Value) -> ArgsError {
    (lookup(id).expect("registered").build)(&args).expect_err("refused")
}

fn text(id: &str, args: Value, input: &[u8]) -> String {
    let out = built(id, args)
        .apply(input)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
    String::from_utf8(out).expect("text")
}

fn failed(id: &str, args: Value, input: &[u8]) -> OpError {
    built(id, args).apply(input).expect_err("fails")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The DER inside a PEM text.
fn der_of(pem_text: &str) -> Vec<u8> {
    pem::parse(pem_text).expect("pem").into_contents()
}

/// Applies `op` at the limit and under it: never a panic, never more than
/// the limit, and the same bytes whenever both fit.
fn check_capped(op: &dyn Operation, input: &[u8], limit: usize) -> Result<(), TestCaseError> {
    let full = op.apply(input);
    match op.apply_within(input, limit) {
        Ok(out) => {
            prop_assert!(out.len() <= limit);
            prop_assert_eq!(Ok(out), full);
        }
        Err(OpError::OutputTooLarge { limit: l }) => {
            prop_assert_eq!(l, limit);
            prop_assert!(full.map_or(true, |out| out.len() > limit));
        }
        Err(other) => prop_assert_eq!(Err(other), full),
    }
    Ok(())
}

// ---- x509-parse ----------------------------------------------------------------

/// Every field of the RFC 8410 §10.2 certificate, as the RFC's dump gives
/// it (serial 56 01 47 4A 2A 8D C3 30, CN "IETF Test Demo", UTCTime
/// 160801121924Z / 401231235959Z, X25519 key 85 20 F0 ..., the three
/// extensions, the Ed25519 signature AF 23 01 ...). OpenSSL 3 agrees on all
/// of it, and gives the fingerprints.
#[test]
fn x509_rfc8410_example_certificate() {
    let expected = "\
Version:              3 (0x2)
Serial number:        6197312946105598768 (0x5601474a2a8dc330)
Signature algorithm:  ed25519 (1.3.101.112)
Issuer
  CN = IETF Test Demo
Validity
  Not before:         2016-08-01 12:19:24 UTC
  Not after:          2040-12-31 23:59:59 UTC
Subject
  CN = IETF Test Demo
Public key
  Algorithm:          1.3.101.110
  Key:                85:20:f0:09:89:30:a7:54:74:8b:7d:dc:b4:3e:f7:5a
                      0d:bf:3a:0d:26:38:1a:f4:eb:a4:a9:8e:aa:9b:4e:6a
Extensions
  basicConstraints (2.5.29.19), critical
    CA:               false
  keyUsage (2.5.29.15)
    Usage:            Key Agreement
  subjectKeyIdentifier (2.5.29.14)
    Key ID:           9b:1f:5e:ed:ed:04:33:85:e4:f7:bc:62:3c:59:75:b9
                      0b:c8:bb:3b
Signature
  Algorithm:          ed25519 (1.3.101.112)
  Value:              af:23:01:fe:dd:c9:e6:ff:c1:cc:a7:3d:74:d6:48:a4
                      39:80:82:cd:db:69:b1:4e:4d:06:ec:f8:1a:25:ce:50
                      d4:c2:c3:eb:74:6c:4e:dd:83:46:85:6e:c8:6f:3d:ce
                      1a:18:65:c5:7a:c2:7b:50:a0:c3:50:07:f5:e7:d9:07
Fingerprints
  MD5:                62e73363413d144c3ea6a814daaf7cb1
  SHA-1:              8b011a41d9b72f9848b1dcbd3a038fa8c9d0a536
  SHA-256:            180516f0a03e4893d234a28f3ad28921bc35d1b12bd35134847240dafb715a11
";
    assert_eq!(
        text("x509-parse", json!({}), RFC8410_CERT.as_bytes()),
        expected
    );
}

/// CyberChef's RSA test certificate (`PEMtoHex.mjs`, quoted in
/// `pubkey.toml`); the values are OpenSSL 3's for the same certificate.
#[test]
fn x509_cyberchef_rsa_certificate() {
    let report = text(
        "x509-parse",
        json!({}),
        cyberchef_input("PEMtoHex: Certificate").as_bytes(),
    );
    for line in [
        "Version:              3 (0x2)",
        "Serial number:        393457086482118466372700667270401517624710591185 \
         (0x44eb39d8207706cbc454b382b402da967246f2d1)",
        "Signature algorithm:  sha256WithRSAEncryption (1.2.840.113549.1.1.11)",
        "  CN = RSA 2048 PublicKey",
        "  Not before:         2021-04-13 21:01:49 UTC",
        "  Not after:          2031-04-11 21:01:49 UTC",
        "  Algorithm:          rsaEncryption (1.2.840.113549.1.1.1)",
        "  Length:             2048 bits",
        "  Modulus:            00:e5:6c:a4:2c:a1:e2:04:08:66:66:1e:56:86:87:20",
        "                      3a:ea:6e:b3:a6:69:26:b8:6e:dd:f0:75:c8:76:e7:33",
        "                      fb",
        "  Exponent:           65537 (0x10001)",
        "  subjectKeyIdentifier (2.5.29.14)",
        "    Key ID:           71:18:51:07:a1:f9:26:a9:43:1d:bc:a6:c2:ac:9d:5b",
        "  authorityKeyIdentifier (2.5.29.35)",
        "  basicConstraints (2.5.29.19), critical",
        "    CA:               true",
        "  Value:              2d:70:66:0e:2c:d3:a7:f5:33:e0:cd:80:e2:70:a5:d0",
        "  MD5:                496bdb9d694585e19beabe81358c0416",
        "  SHA-1:              7bc595b8409aa979c9de525bb035308a3511dda8",
        "  SHA-256:            aff2e841032bde76a300598cb17e7d8ac88a1925da5384d680064f65aec6a4b4",
    ] {
        assert!(report.lines().any(|l| l == line), "{line}\n{report}");
    }
}

#[test]
fn x509_every_input_format_gives_the_same_report() {
    let der = der_of(RFC8410_CERT);
    let from_pem = text("x509-parse", json!({}), RFC8410_CERT.as_bytes());
    let spaced: String = hex(&der)
        .as_bytes()
        .chunks(8)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" \n");
    let b64 = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(&der)
    };
    let upper = hex(&der).to_uppercase();
    for (format, input) in [
        ("hex", spaced.into_bytes()),
        ("hex", upper.into_bytes()),
        ("base64", format!(" {b64}\n").into_bytes()),
        ("der", der.clone()),
    ] {
        assert_eq!(
            text("x509-parse", json!({ "input_format": format }), &input),
            from_pem,
            "{format}"
        );
    }
}

/// A certificate generated here with every field the report names.
fn generated(cn: &str) -> String {
    use rcgen::{
        BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
        KeyUsagePurpose, SanType, SerialNumber,
    };
    let mut params = CertificateParams::new(vec!["example.test".to_owned()]).expect("params");
    params.distinguished_name.push(DnType::CommonName, cn);
    params
        .distinguished_name
        .push(DnType::OrganizationName, "HEXE test");
    params.serial_number = Some(SerialNumber::from(vec![1, 2, 3, 4, 5]));
    params.not_before = rcgen::date_time_ymd(2024, 1, 2);
    params.not_after = rcgen::date_time_ymd(2034, 1, 2);
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(2));
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyCertSign,
    ];
    params.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::ServerAuth,
        ExtendedKeyUsagePurpose::ClientAuth,
    ];
    params.subject_alt_names.extend([
        SanType::IpAddress("192.0.2.1".parse().expect("ip")),
        SanType::IpAddress("2001:db8::1".parse().expect("ip")),
        SanType::Rfc822Name("a@example.test".try_into().expect("ia5")),
        SanType::URI("https://example.test/".try_into().expect("ia5")),
    ]);
    let key = KeyPair::generate().expect("key");
    params.self_signed(&key).expect("signs").pem()
}

#[test]
fn x509_generated_certificate_fields() {
    let report = text("x509-parse", json!({}), generated("hexe.test").as_bytes());
    for line in [
        "Serial number:        4328719365 (0x0102030405)",
        "Signature algorithm:  ecdsa-with-SHA256 (1.2.840.10045.4.3.2)",
        "  CN = hexe.test",
        "  O = HEXE test",
        "  Not before:         2024-01-02 00:00:00 UTC",
        "  Not after:          2034-01-02 00:00:00 UTC",
        "  Algorithm:          id-ecPublicKey (1.2.840.10045.2.1)",
        "  Curve:              prime256v1 (1.2.840.10045.3.1.7)",
        "  Length:             256 bits",
        "    Name:             DNS: example.test",
        "    Name:             IP: 192.0.2.1",
        "    Name:             IP: 2001:db8::1",
        "    Name:             Email: a@example.test",
        "    Name:             URI: https://example.test/",
        "    Usage:            TLS server authentication",
        "    Usage:            TLS client authentication",
        "    Usage:            Digital Signature, Key Cert Sign",
        "    CA:               true",
        "    Path length:      2",
    ] {
        assert!(report.lines().any(|l| l == line), "{line}\n{report}");
    }
}

/// A crafted name cannot add a line to the report or turn its text around.
#[test]
fn x509_names_are_escaped_onto_one_line() {
    let report = text(
        "x509-parse",
        json!({}),
        generated("evil\nSerial number:        1\u{202e}x\\").as_bytes(),
    );
    assert!(
        report
            .lines()
            .any(|l| l == "  CN = evil\\x0aSerial number:        1\\u{202e}x\\\\"),
        "{report}"
    );
    assert_eq!(
        report
            .lines()
            .filter(|l| l.starts_with("Serial number:"))
            .count(),
        1
    );
}

#[test]
fn x509_reports_every_certificate_of_a_bundle() {
    let bundle = format!(
        "chain:\n{RFC8410_CERT}\n{RSA}\n{SPKI}",
        RSA = cyberchef_input("PEMtoHex: Certificate"),
        SPKI = RFC8410_SPKI
    );
    let report = text("x509-parse", json!({}), bundle.as_bytes());
    assert!(report.starts_with("Certificate 1 of 2\nVersion:"));
    assert!(report.contains("\n\nCertificate 2 of 2\nVersion:"));
    assert!(report.contains("CN = IETF Test Demo"));
    assert!(report.contains("CN = RSA 2048 PublicKey"));
}

#[test]
fn x509_notes_trailing_data() {
    let mut der = der_of(RFC8410_CERT);
    der.extend_from_slice(&[0, 0, 0]);
    let report = text("x509-parse", json!({ "input_format": "der" }), &der);
    assert!(report.ends_with("\nTrailing data:        3 bytes after the certificate\n"));
}

#[test]
fn x509_refuses_what_is_not_a_certificate() {
    let none = failed("x509-parse", json!({}), RFC8410_SPKI.as_bytes());
    assert_eq!(
        none.to_string(),
        "no -----BEGIN CERTIFICATE----- block at byte 0"
    );
    let garbage = failed(
        "x509-parse",
        json!({}),
        b"x\n-----BEGIN CERTIFICATE-----\nMAA=\n-----END CERTIFICATE-----\n",
    );
    let OpError::Invalid { offset, message } = garbage else {
        panic!("{garbage:?}")
    };
    assert_eq!(offset, 2);
    assert!(message.starts_with("not an X.509 certificate"), "{message}");
    assert_eq!(
        failed("x509-parse", json!({ "input_format": "hex" }), b"30 0g"),
        OpError::Invalid {
            offset: 4,
            message: "not a hex digit".to_owned()
        }
    );
    assert_eq!(
        failed("x509-parse", json!({ "input_format": "hex" }), b"300"),
        OpError::Invalid {
            offset: 3,
            message: "odd number of hex digits".to_owned()
        }
    );
    assert!(matches!(
        failed("x509-parse", json!({ "input_format": "base64" }), b"MA*A"),
        OpError::Invalid { offset: 0, .. }
    ));
    let truncated = der_of(RFC8410_CERT);
    assert!(matches!(
        failed(
            "x509-parse",
            json!({ "input_format": "der" }),
            truncated.get(..100).expect("long")
        ),
        OpError::Invalid { offset: 0, .. }
    ));
    assert_eq!(
        refused("x509-parse", json!({ "input_format": "text" })).key(),
        Some("input_format")
    );
}

#[test]
fn x509_empty_input_is_empty_output() {
    for format in ["pem", "hex", "base64", "der"] {
        let op = built("x509-parse", json!({ "input_format": format }));
        assert_eq!(op.apply(b""), Ok(Vec::new()), "{format}");
    }
    assert_eq!(built("x509-parse", json!({})).apply(b" \n"), Ok(Vec::new()));
}

#[test]
fn x509_caps_its_input_and_its_output() {
    let op = built("x509-parse", json!({}));
    let mut big = RFC8410_CERT.as_bytes().to_vec();
    big.resize(MAX_INPUT, b'\n');
    assert!(op.apply(&big).is_ok(), "at the cap");
    big.push(b'\n');
    assert!(matches!(op.apply(&big), Err(OpError::Refused(_))));
    assert_eq!(
        op.apply_within(RFC8410_CERT.as_bytes(), 100),
        Err(OpError::OutputTooLarge { limit: 100 })
    );
    let cost = op.cost(MAX_INPUT);
    assert!(cost.work > op.cost(0).work && cost.memory > op.cost(0).memory);
}

// ---- pem-to-hex and hex-to-pem -------------------------------------------------

/// The DER of the RFC 8410 §10.1 public key: SEQUENCE { SEQUENCE { OID
/// 1.3.101.112 }, BIT STRING 00 || the 32-byte key 19 BF 44 ... }.
const RFC8410_SPKI_HEX: &str =
    "302a300506032b657003210019bf44096984cdfe8541bac167dc3b96c85086aa30b6b6cb0c5c38ad703166e1";

#[test]
fn pem_to_hex_rfc8410_public_key() {
    assert_eq!(
        text("pem-to-hex", json!({}), RFC8410_SPKI.as_bytes()),
        RFC8410_SPKI_HEX
    );
    // The same block with RFC 1421 headers, CRLF lines and text around it.
    let wrapped = format!(
        "key follows\r\n-----BEGIN PUBLIC KEY-----\r\nComment: test\r\n\r\n{}\r\n-----END PUBLIC KEY-----\r\ntrailer",
        RFC8410_SPKI.lines().nth(1).expect("body")
    );
    assert_eq!(
        text("pem-to-hex", json!({}), wrapped.as_bytes()),
        RFC8410_SPKI_HEX
    );
}

/// RFC 8410 §10.1 again, the other way: its hex with the label `PUBLIC KEY`
/// is the RFC's PEM text.
#[test]
fn hex_to_pem_rfc8410_public_key() {
    assert_eq!(
        text(
            "hex-to-pem",
            json!({ "header": "PUBLIC KEY", "line_ending": "lf" }),
            RFC8410_SPKI_HEX.as_bytes()
        ),
        format!("{RFC8410_SPKI}\n")
    );
    let crlf = text(
        "hex-to-pem",
        json!({ "header": "PUBLIC KEY" }),
        RFC8410_SPKI_HEX.as_bytes(),
    );
    assert_eq!(crlf, format!("{}\r\n", RFC8410_SPKI.replace('\n', "\r\n")));
    // CyberChef's default label; 64 characters a line.
    let cert = text(
        "hex-to-pem",
        json!({}),
        hex(&der_of(RFC8410_CERT)).as_bytes(),
    );
    assert!(cert.starts_with("-----BEGIN CERTIFICATE-----\r\nMIIBLDCB36ADAgECAghWAUdKKo3DMDAFBgMrZXAwGTEXMBUGA1UEAwwOSUVURiBU\r\nZXN0"));
    assert!(cert.ends_with("\r\n-----END CERTIFICATE-----\r\n"));
}

#[test]
fn pem_to_hex_framing() {
    // Every block, in order, one per line; other labels and text ignored.
    let two = format!("{RFC8410_SPKI}\n\n{RFC8410_CERT}");
    let out = text("pem-to-hex", json!({}), two.as_bytes());
    assert_eq!(
        out,
        format!("{RFC8410_SPKI_HEX}\n{}", hex(&der_of(RFC8410_CERT)))
    );
    assert_eq!(text("pem-to-hex", json!({}), b"no pem here"), "");
    // A BEGIN without a valid label is not a block.
    for passed_over in [
        "-----BEGIN -----\nQQ==\n-----END -----",
        "-----BEGIN  A-----\nQQ==\n-----END  A-----",
        "-----BEGIN A--B-----\nQQ==\n-----END A--B-----",
    ] {
        assert_eq!(
            text("pem-to-hex", json!({}), passed_over.as_bytes()),
            "",
            "{passed_over}"
        );
    }
    let long = "L".repeat(super::common::MAX_LABEL + 1);
    let long_block = format!("-----BEGIN {long}-----\nQQ==\n-----END {long}-----");
    assert_eq!(text("pem-to-hex", json!({}), long_block.as_bytes()), "");
    // A footer for another label is not this block's footer.
    assert_eq!(
        failed(
            "pem-to-hex",
            json!({}),
            b"x-----BEGIN A-----\nQQ==\n-----END B-----"
        ),
        OpError::Invalid {
            offset: 1,
            message: "PEM footer '-----END A-----' not found".to_owned()
        }
    );
    // A body that is not Base64 fails at its block.
    let bad = failed(
        "pem-to-hex",
        json!({}),
        b"ab-----BEGIN A-----\nQ*Q=\n-----END A-----",
    );
    let OpError::Invalid { offset, message } = bad else {
        panic!("{bad:?}")
    };
    assert_eq!(offset, 2);
    assert!(
        message.starts_with("PEM block 'A': invalid data"),
        "{message}"
    );
}

#[test]
fn hex_to_pem_arguments_and_input() {
    for bad in ["", " A", "A-", "A  B", "A\nB", "CERT\u{e9}"] {
        assert_eq!(
            refused("hex-to-pem", json!({ "header": bad })).key(),
            Some("header"),
            "{bad:?}"
        );
    }
    assert!(matches!(
        refused("hex-to-pem", json!({ "header": "A".repeat(129) })),
        ArgsError::TooLong { .. }
    ));
    assert_eq!(
        text(
            "hex-to-pem",
            json!({ "header": "X509 CRL", "line_ending": "lf" }),
            b"41"
        ),
        "-----BEGIN X509 CRL-----\nQQ==\n-----END X509 CRL-----\n"
    );
    assert_eq!(text("hex-to-pem", json!({}), b" \n"), "");
    assert_eq!(
        failed("hex-to-pem", json!({}), b"41 4x"),
        OpError::Invalid {
            offset: 4,
            message: "not a hex digit".to_owned()
        }
    );
}

#[test]
fn pem_operations_cap_input_and_output() {
    let to_hex = built("pem-to-hex", json!({}));
    let mut big = RFC8410_SPKI.as_bytes().to_vec();
    big.resize(MAX_INPUT, b' ');
    assert_eq!(
        to_hex.apply(&big).map(|o| o.len()),
        Ok(RFC8410_SPKI_HEX.len())
    );
    big.push(b' ');
    assert!(matches!(to_hex.apply(&big), Err(OpError::Refused(_))));
    assert_eq!(
        to_hex.apply_within(RFC8410_SPKI.as_bytes(), 10),
        Err(OpError::OutputTooLarge { limit: 10 })
    );
    let from_hex = built("hex-to-pem", json!({}));
    let full = from_hex
        .apply(RFC8410_SPKI_HEX.as_bytes())
        .expect("encodes");
    assert_eq!(
        from_hex.apply_within(RFC8410_SPKI_HEX.as_bytes(), full.len()),
        Ok(full.clone())
    );
    assert_eq!(
        from_hex.apply_within(RFC8410_SPKI_HEX.as_bytes(), full.len() - 1),
        Err(OpError::OutputTooLarge {
            limit: full.len() - 1
        })
    );
}

// ---- CyberChef's own pairs -------------------------------------------------

#[test]
fn cyberchef_pubkey_test_pairs_give_the_same_output() {
    let cases = cyberchef_cases();
    assert_eq!(cases.len(), 10);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let steps = case["steps"].as_array().expect("steps");
        let mut r = Recipe::new("case");
        for (i, step) in steps.iter().enumerate() {
            r.operations.push(
                op_from_toml_table(step.as_table().expect("a table"), i + 1).expect("a step"),
            );
        }
        let out = r
            .build(OpRegistry::builtin(), Profile::Workbench)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .run(
                case["input"].as_str().expect("input").as_bytes(),
                &RunLimits::default(),
            );
        let error = case.get("run_error").or_else(|| case.get("expected_error"));
        if let Some(want) = error {
            if case.get("run_error").is_some() {
                assert!(case.get("why").is_some(), "{name}: say why");
            }
            let RunStatus::Failed { error, .. } = &out.status else {
                panic!("{name}: {:?}", out.status)
            };
            let want = want.as_str().expect("text");
            assert!(error.to_string().starts_with(want), "{name}: {error}");
            continue;
        }
        assert_eq!(out.status, RunStatus::Ran, "{name}");
        assert_eq!(
            String::from_utf8_lossy(&out.output),
            case["expected"].as_str().expect("expected"),
            "{name}"
        );
    }
}

// ---- hostile input ------------------------------------------------------------

fn any_input() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..300),
        "[0-9a-fA-F \n]{0,200}".prop_map(String::into_bytes),
        "[A-Za-z0-9+/=\n-]{0,200}".prop_map(String::into_bytes),
    ]
}

/// The RFC 8410 certificate with some bytes changed and maybe cut short.
fn mutated_cert() -> impl Strategy<Value = Vec<u8>> {
    let der = der_of(RFC8410_CERT);
    let len = der.len();
    (prop::collection::vec((0..len, any::<u8>()), 1..6), 0..=len).prop_map(move |(edits, cut)| {
        let mut d = der.clone();
        for (at, b) in edits {
            if let Some(slot) = d.get_mut(at) {
                *slot = b;
            }
        }
        d.truncate(cut.max(1));
        d
    })
}

proptest! {
    #[test]
    fn x509_never_panics_and_respects_the_cap(
        format in prop::sample::select(vec!["pem", "hex", "base64", "der"]),
        input in any_input(),
        limit in 0usize..2000,
    ) {
        let op = built("x509-parse", json!({ "input_format": format }));
        check_capped(op.as_ref(), &input, limit)?;
    }

    #[test]
    fn x509_mutated_certificates_never_panic(der in mutated_cert(), limit in 0usize..3000) {
        let op = built("x509-parse", json!({ "input_format": "der" }));
        check_capped(op.as_ref(), &der, limit)?;
    }

    #[test]
    fn asn1_never_panics_and_respects_the_cap(
        input in prop_oneof![any_input(), any_der(), mutated_cert().prop_map(|d| hex(&d).into_bytes())],
        start in 0i64..40,
        truncate in 0i64..40,
        limit in 0usize..2000,
    ) {
        let op = built(
            "asn1-parse",
            json!({ "start_index": start * 2, "truncate_length": truncate }),
        );
        check_capped(op.as_ref(), &input, limit)?;
    }

    #[test]
    fn pem_operations_never_panic_and_respect_the_cap(
        input in prop_oneof![
            any_input(),
            "(-----BEGIN [A-Z ]{0,6}-----|-----END [A-Z]{0,3}-----|[A-Za-z0-9+/=:\r\n ]{0,20}){0,8}"
                .prop_map(String::into_bytes),
        ],
        lf: bool,
        limit in 0usize..500,
    ) {
        check_capped(built("pem-to-hex", json!({})).as_ref(), &input, limit)?;
        let ending = if lf { "lf" } else { "crlf" };
        let op = built("hex-to-pem", json!({ "line_ending": ending }));
        check_capped(op.as_ref(), &input, limit)?;
    }

    #[test]
    fn hex_to_pem_and_back_round_trips(
        bytes in prop::collection::vec(any::<u8>(), 1..300),
        label in "[A-Z0-9]{1,8}( [A-Z0-9]{1,8}){0,2}",
        lf: bool,
    ) {
        let ending = if lf { "lf" } else { "crlf" };
        let pem_text = built("hex-to-pem", json!({ "header": label, "line_ending": ending }))
            .apply(hex(&bytes).as_bytes())
            .expect("encodes");
        prop_assert_eq!(pem::parse(&pem_text).map(pem::Pem::into_contents), Ok(bytes.clone()));
        let back = built("pem-to-hex", json!({})).apply(&pem_text).expect("decodes");
        prop_assert_eq!(back, hex(&bytes).into_bytes());
    }
}

/// Hex of random DER-ish trees: well-formed lengths, random tags (so random
/// classes, constructed bits and primitive contents).
fn any_der() -> impl Strategy<Value = Vec<u8>> {
    let leaf = (any::<u8>(), prop::collection::vec(any::<u8>(), 0..12))
        .prop_map(|(tag, content)| tlv(&format!("{:02x}", tag & !0x20), &hex(&content)));
    leaf.prop_recursive(6, 64, 6, |inner| {
        (
            prop::sample::select(vec![0x30u8, 0x31, 0xa0, 0xa3, 0x04, 0x03, 0x61]),
            prop::collection::vec(inner, 0..6),
        )
            .prop_map(|(tag, children)| {
                let content = children.concat();
                // A BIT STRING's content starts with its unused-bits count.
                let content = if tag == 0x03 {
                    format!("00{content}")
                } else {
                    content
                };
                tlv(&format!("{tag:02x}"), &content)
            })
    })
    .prop_map(String::into_bytes)
}

// ---- asn1-parse ----------------------------------------------------------------

/// A DER element as hex: `tag`, the length (short or long form), `content`.
fn tlv(tag: &str, content: &str) -> String {
    let len = content.len() / 2;
    let length = if len < 0x80 {
        format!("{len:02x}")
    } else {
        let bytes: Vec<u8> = len
            .to_be_bytes()
            .into_iter()
            .skip_while(|b| *b == 0)
            .collect();
        format!("{:02x}{}", 0x80 | bytes.len(), hex(&bytes))
    };
    format!("{tag}{length}{content}")
}

/// `levels` SEQUENCEs nested in each other, and each one's header (hex),
/// outermost first.
fn nested(levels: usize) -> (String, Vec<String>) {
    let mut der = String::new();
    let mut headers = Vec::new();
    for _ in 0..levels {
        let wrapped = tlv("30", &der);
        headers.push(
            wrapped
                .get(..wrapped.len() - der.len())
                .expect("header")
                .to_owned(),
        );
        der = wrapped;
    }
    headers.reverse();
    (der, headers)
}

fn asn1(args: Value, hex_text: &str) -> Result<String, OpError> {
    built("asn1-parse", args)
        .apply(hex_text.as_bytes())
        .map(|out| String::from_utf8(out).expect("text"))
}

/// The tree of the RFC 8410 §10.2 certificate as the RFC's own dump gives
/// it (offsets 0 to 237: the [0] version 2, serial, Ed25519 algorithm, the
/// two names, the UTCTimes, the X25519 key, the three extensions with their
/// encapsulated values, the signature), and as `openssl asn1parse` agrees.
#[test]
fn asn1_rfc8410_example_certificate() {
    let expected = "\
SEQUENCE
  SEQUENCE
    [0]
      INTEGER 2
    INTEGER 6197312946105598768
    SEQUENCE
      OBJECT IDENTIFIER ed25519 (1.3.101.112)
    SEQUENCE
      SET
        SEQUENCE
          OBJECT IDENTIFIER commonName (2.5.4.3)
          UTF8String 'IETF Test Demo'
    SEQUENCE
      UTCTime 160801121924Z
      UTCTime 401231235959Z
    SEQUENCE
      SET
        SEQUENCE
          OBJECT IDENTIFIER commonName (2.5.4.3)
          UTF8String 'IETF Test Demo'
    SEQUENCE
      SEQUENCE
        OBJECT IDENTIFIER 1.3.101.110
      BIT STRING 8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a
    [3]
      SEQUENCE
        SEQUENCE
          OBJECT IDENTIFIER basicConstraints (2.5.29.19)
          BOOLEAN TRUE
          OCTET STRING, encapsulates
            SEQUENCE
              BOOLEAN FALSE
        SEQUENCE
          OBJECT IDENTIFIER keyUsage (2.5.29.15)
          BOOLEAN FALSE
          OCTET STRING, encapsulates
            BIT STRING (3 unused bits) 08
        SEQUENCE
          OBJECT IDENTIFIER subjectKeyIdentifier (2.5.29.14)
          BOOLEAN FALSE
          OCTET STRING, encapsulates
            OCTET STRING 9b1f5eeded043385e4f7bc623c5975b90bc8bb3b
  SEQUENCE
    OBJECT IDENTIFIER ed25519 (1.3.101.112)
  BIT STRING af2301feddc9e6ffc1cca73d74d648a4..(64 bytes)..1a1865c57ac27b50a0c35007f5e7d907
";
    let der = hex(&der_of(RFC8410_CERT));
    assert_eq!(asn1(json!({}), &der).as_deref(), Ok(expected));
    // Upper case and whitespace are read the same (CyberChef strips `\s`).
    let spaced: String = der
        .to_uppercase()
        .as_bytes()
        .chunks(2)
        .map(|pair| String::from_utf8_lossy(pair).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(asn1(json!({}), &spaced).as_deref(), Ok(expected));
}

/// RFC 8410 §4 / §10.1: the Ed25519 public key structure
/// (SEQUENCE { SEQUENCE { OID 1.3.101.112 }, BIT STRING 19 BF 44 ... }).
#[test]
fn asn1_rfc8410_public_key() {
    assert_eq!(
        asn1(json!({}), &hex(&der_of(RFC8410_SPKI))).as_deref(),
        Ok(
            "SEQUENCE\n  SEQUENCE\n    OBJECT IDENTIFIER ed25519 (1.3.101.112)\n  BIT STRING \
            19bf44096984cdfe8541bac167dc3b96c85086aa30b6b6cb0c5c38ad703166e1\n"
        )
    );
}

#[test]
fn asn1_start_index_and_truncation() {
    let der = hex(&der_of(RFC8410_CERT));
    // Hex digit 8 is byte 4: the TBSCertificate, then the elements after it.
    let from_tbs = asn1(json!({ "start_index": 8 }), &der).expect("parses");
    assert!(from_tbs.starts_with("SEQUENCE\n  [0]\n    INTEGER 2\n"));
    assert!(from_tbs.ends_with("SEQUENCE\n  OBJECT IDENTIFIER ed25519 (1.3.101.112)\nBIT STRING af2301feddc9e6ffc1cca73d74d648a4..(64 bytes)..1a1865c57ac27b50a0c35007f5e7d907\n"));
    let whole = asn1(json!({ "truncate_length": 0 }), &der).expect("parses");
    assert!(whole.contains(
        "BIT STRING af2301feddc9e6ffc1cca73d74d648a4398082cddb69b14e4d06ecf81a25ce50\
         d4c2c3eb746c4edd8346856ec86f3dce1a1865c57ac27b50a0c35007f5e7d907\n"
    ));
    let short = asn1(json!({ "truncate_length": 4 }), &der).expect("parses");
    assert!(
        short.contains("OCTET STRING 9b1f..(20 bytes)..bb3b\n"),
        "{short}"
    );
    assert_eq!(
        refused("asn1-parse", json!({ "start_index": 7 })).key(),
        Some("start_index")
    );
    assert_eq!(
        asn1(json!({ "start_index": 4 }), "05 00"),
        Err(OpError::Invalid {
            offset: 5,
            message: "the starting index is past the end (2 bytes of DER)".to_owned()
        })
    );
}

#[test]
fn asn1_values() {
    for (input, line) in [
        ("020101", "INTEGER 1"),
        ("0201ff", "INTEGER -1"),
        ("02020080", "INTEGER 128"),
        ("020900ffffffffffffffff", "INTEGER 0x00ffffffffffffffff"),
        ("0a0103", "ENUMERATED 3"),
        ("0500", "NULL"),
        ("3000", "SEQUENCE {}"),
        ("0c03610a62", "UTF8String 'a\\x0ab'"),
        ("1e0400410042", "BMPString 'AB'"),
        ("130474657374", "PrintableString 'test'"),
        ("8203616263", "[2] 'abc'"),
        ("8102ff00", "[1] ff00"),
        ("4100", "[APPLICATION 1] (empty)"),
        ("c10101", "[PRIVATE 1] 01"),
        ("a0020500", "[0]"),
        ("0403020101", "OCTET STRING, encapsulates"),
        ("04053003010105", "OCTET STRING 3003010105"),
        ("0d03814a01", "RELATIVE-OID 202.1"),
        ("090103", "REAL 03"),
    ] {
        let tree = asn1(json!({}), input);
        assert!(
            tree.as_ref().is_ok_and(|t| t.lines().next() == Some(line)),
            "{input}: {tree:?}"
        );
    }
}

#[test]
fn asn1_refuses_what_is_not_der() {
    let at = |input: &str| match asn1(json!({}), input) {
        Err(OpError::Invalid { offset, message }) => (offset, message),
        other => panic!("{input}: {other:?}"),
    };
    assert_eq!(at("30 03 05 00 zz").0, 12);
    assert_eq!(at("300").1, "odd number of hex digits");
    // TX-T2R regression: plain words, not `DerConstraintFailed(...)`.
    assert_eq!(
        at("3080 0500 0000"),
        (0, "indefinite length (BER, not DER)".to_owned())
    );
    assert_eq!(
        at("3004 3080 0000"),
        (5, "indefinite length (BER, not DER)".to_owned())
    );
    // A high tag number before the 0x80.
    assert_eq!(at("bf8102 80 0000").1, "indefinite length (BER, not DER)");
    let (offset, message) = at("3004 0202 0001");
    assert_eq!(offset, 5);
    assert!(message.starts_with("INTEGER: "), "{message}");
    assert!(at("010105").1.starts_with("BOOLEAN: "));
    assert_eq!(at("2400").1, "constructed OCTET STRING (BER, not DER)");
    assert_eq!(
        at("3005 0500").1,
        "element claims 5 bytes of content and 2 follow"
    );
    // 70 nested SEQUENCEs: refused at the 65th, not recursed into.
    let (deep, headers) = nested(70);
    let (offset, message) = at(&deep);
    assert_eq!(message, "nested deeper than 64 levels");
    assert_eq!(
        offset,
        headers.iter().take(64).map(String::len).sum::<usize>()
    );
    // An OCTET STRING whose content nests too deep is shown as hex instead.
    let wrapped = tlv("04", &deep);
    let tree = asn1(json!({ "truncate_length": 0 }), &wrapped).expect("hex fallback");
    let inner = deep;
    assert_eq!(tree, format!("OCTET STRING {inner}\n"));
}

#[test]
fn asn1_caps_elements_input_and_output() {
    let many = "0500".repeat(super::asn1_parse::MAX_ELEMENTS);
    assert!(asn1(json!({}), &many).is_ok());
    let over = format!("{many}0500");
    assert!(matches!(asn1(json!({}), &over), Err(OpError::Refused(_))));
    let op = built("asn1-parse", json!({}));
    let big = vec![b' '; MAX_INPUT + 1];
    assert!(matches!(op.apply(&big), Err(OpError::Refused(_))));
    let der = hex(&der_of(RFC8410_CERT));
    assert_eq!(
        op.apply_within(der.as_bytes(), 50),
        Err(OpError::OutputTooLarge { limit: 50 })
    );
    assert_eq!(op.apply(b""), Ok(Vec::new()));
    assert!(op.cost(1000).work > op.cost(0).work);
}
